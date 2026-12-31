use std::collections::{BTreeMap, HashMap, HashSet};

use laravel::auth::{Auth, Authorizable};
use laravel::db::{self, AfterCommitError, DatabaseError};
use laravel::http::{IntoResponse, Json, Request, Response, StatusCode, UploadedFile, header};
use laravel::inertia::{Inertia, props};
use laravel::numeric::Decimal;
use laravel::prelude::Params;
use laravel::str::{self, Uuid};
use laravel::time::ToSpan;
use laravel::time::civil::Date;
use laravel::validation::{ValidRequest, Validate};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::accounting::card_matching::left_out_lines;
use crate::accounting::reconciliation::{StatementPageImage, round_to_minor_units, statement_line_amount};
use crate::accounting::reconciliation_smart::AUTO_MATCH_DAYS;
use crate::accounting::{
    CreateFinancialAccountInput, CreateReconciliationInput, ExtractedStatementLineInput, FinancialAccountService,
    ImportedStatementLines, LedgerCandidate, ReconciliationService, ReconfigureReconciliationInput,
    StatementDocumentInput, StatementLineInput, UpdateFinancialAccountInput, business_year, compute_exceptions,
    compute_match_suggestions, date_in_timezone, detect_statement_metadata, parse_strict_decimal,
};
use crate::http::handlers::workspaces::{current_workspace, shared_workspace_props};
use crate::http::json::wants_inertia_or_html;
use crate::ingestion::IngestionActor;
use crate::lock_order::lock_financial_account_scope;
use crate::migration::write_authority::assert_operational_write_allowed;
use crate::models::{User, WorkspacePolicy, WorkspaceRole};
use crate::statement_reading::StatementReading;
use crate::statement_reading::bridge::{
    AddedLine, OtherImport, PrintedLine, lines_added_by_other_reads, lock_reads_of_file, mark_lines_of_other_reads,
};
use crate::statement_reading::extraction::StatementExtraction;
use crate::statement_reading::pdf::{prepare_pdf, read_text_layer_for_manual_metadata};
use crate::tenancy::with_workspace_context;

const MAX_STATEMENT_UPLOAD_BYTES: usize = 15 * 1024 * 1024;
const MAX_STATEMENT_BASE64_BYTES: usize = (MAX_STATEMENT_UPLOAD_BYTES / 3 + 2) * 4 + 1024;

#[derive(Deserialize)]
pub struct WorkspaceIdParam {
    #[allow(dead_code)]
    slug: String,
    id: Uuid,
}

#[derive(Deserialize)]
pub struct WorkspaceRecLineParam {
    #[allow(dead_code)]
    slug: String,
    id: Uuid,
    line_id: Uuid,
}

#[derive(Deserialize)]
pub struct WorkspaceRecPageParam {
    #[allow(dead_code)]
    slug: String,
    id: Uuid,
    page: i32,
}

#[derive(Deserialize)]
pub struct WorkspaceRecCommentParam {
    #[allow(dead_code)]
    slug: String,
    id: Uuid,
    comment_id: Uuid,
}

#[derive(Deserialize, Validate)]
#[validate(authenticated)]
pub struct UploadStatementForm {
    #[serde(default)]
    file: Option<UploadedFile>,
    #[serde(default)]
    filename: Option<String>,
    #[serde(default)]
    content_type: Option<String>,
    #[serde(default)]
    data_base64: Option<String>,
}

#[derive(Deserialize)]
struct CreateCommentPayload {
    body: String,
    #[serde(default)]
    statement_line_id: Option<Uuid>,
}

#[derive(Deserialize)]
struct CreateFinancialAccountPayload {
    account_id: Uuid,
    name: String,
    #[serde(default)]
    institution_name: Option<String>,
    #[serde(default)]
    account_mask: Option<String>,
    account_kind: String,
    #[serde(default)]
    currency_code: Option<String>,
}

#[derive(Deserialize)]
struct UpdateFinancialAccountPayload {
    #[serde(default)]
    account_id: Option<Uuid>,
    name: String,
    #[serde(default)]
    institution_name: Option<String>,
    #[serde(default)]
    account_mask: Option<String>,
    #[serde(default)]
    currency_code: Option<String>,
    #[serde(default)]
    is_active: Option<bool>,
}

#[derive(Deserialize)]
struct CreateReconciliationPayload {
    financial_account_id: Uuid,
    statement_start_date: String,
    statement_end_date: String,
    #[serde(default)]
    beginning_balance: Option<String>,
    statement_ending_balance: String,
}

#[derive(Deserialize)]
struct StatementLinePayload {
    transaction_date: Option<String>,
    description: Option<String>,
    #[serde(default)]
    reference: Option<String>,
    amount: Option<String>,
    #[serde(default)]
    external_id: Option<String>,
    #[serde(default)]
    bbox: Option<[i32; 4]>,
    #[serde(default)]
    page: Option<i32>,
}

impl StatementLinePayload {
    /// The request middleware turns an empty field into null, which only this line should be refused for.
    fn read(self) -> laravel::Result<StatementLineInput> {
        let transaction_date = self.transaction_date.unwrap_or_default();
        let transaction_date = transaction_date.trim().parse().map_err(|_| {
            laravel::Error::msg(format!(
                "'{transaction_date}' is not a valid date in the form YYYY-MM-DD"
            ))
        })?;
        Ok(StatementLineInput {
            transaction_date,
            description: self.description.unwrap_or_default(),
            reference: self.reference,
            amount: parse_strict_decimal(&self.amount.unwrap_or_default())?,
            external_id: self.external_id,
            bbox: self.bbox,
            page: self.page,
        })
    }
}

#[derive(Deserialize)]
struct AddStatementLinesPayload {
    lines: Vec<StatementLinePayload>,
}

#[derive(Deserialize)]
struct MatchLinePayload {
    journal_line_ids: Vec<Uuid>,
}

#[derive(Deserialize)]
struct IgnoreLinePayload {
    ignored: bool,
}

#[derive(Default, Deserialize)]
struct FinalizeReconciliationPayload {
    #[serde(default)]
    reason: Option<String>,
}

#[derive(Deserialize)]
struct ReopenReconciliationPayload {
    reason: String,
}

fn parse_date(raw: &str, field: &str) -> laravel::Result<Date> {
    raw.trim()
        .parse::<Date>()
        .map_err(|e| laravel::Error::msg(format!("Invalid {field} '{raw}': {e}")))
}

fn parse_json<T: serde::de::DeserializeOwned>(request: &Request) -> laravel::Result<T> {
    crate::http::json::parse_json(request)
}

pub(crate) fn map_domain_err<T>(res: laravel::Result<T>) -> laravel::Result<T> {
    match res {
        Ok(v) => Ok(v),
        Err(err) => {
            // A database error quotes the SQL, and work that fails after the commit is no refusal: the change is saved.
            // As a 500, both go to the log and their text stays out of the response.
            if err.status() != StatusCode::INTERNAL_SERVER_ERROR
                || err.is::<DatabaseError>()
                || err.is::<AfterCommitError>()
            {
                return Err(err);
            }
            let msg = err.to_string();
            if msg.contains("not found") || msg.contains("Not found") {
                laravel::abort!(404, "{msg}");
            }
            laravel::abort!(422, "{msg}");
        }
    }
}

pub async fn financial_accounts_index(auth: Auth<User>, request: Request) -> laravel::Result<Json<Value>> {
    let Some(user) = auth.user().await? else {
        laravel::abort!(401, "Authentication required");
    };
    let current = current_workspace(&request)?;
    user.authorize(WorkspacePolicy::view, &current.workspace).await?;

    let ws_id = current.workspace.id;
    let actor_id = Some(user.id as i64);
    let role = current.role;

    let accounts = with_workspace_context(ws_id, actor_id, role, async move |_ctx| {
        FinancialAccountService::list(ws_id).await
    })
    .await?;

    Ok(Json(json!({ "financial_accounts": accounts })))
}

pub async fn financial_accounts_store(
    auth: Auth<User>,
    request: Request,
) -> laravel::Result<(StatusCode, Json<Value>)> {
    let Some(user) = auth.user().await? else {
        laravel::abort!(401, "Authentication required");
    };
    let current = current_workspace(&request)?;
    user.authorize(WorkspacePolicy::manage_coa, &current.workspace).await?;
    let payload: CreateFinancialAccountPayload = parse_json(&request)?;

    let ws_id = current.workspace.id;
    let actor_id = Some(user.id as i64);
    let role = current.role;

    let input = CreateFinancialAccountInput {
        account_id: payload.account_id,
        name: payload.name,
        institution_name: payload.institution_name,
        account_mask: payload.account_mask,
        account_kind: payload.account_kind,
        currency_code: payload.currency_code,
    };

    let res = with_workspace_context(ws_id, actor_id, role, async move |_ctx| {
        FinancialAccountService::create(ws_id, input).await
    })
    .await;

    let created = map_domain_err(res)?;
    Ok((StatusCode::CREATED, Json(json!({ "financial_account": created }))))
}

pub async fn financial_accounts_update(
    auth: Auth<User>,
    Params(WorkspaceIdParam { id, .. }): Params<WorkspaceIdParam>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    let Some(user) = auth.user().await? else {
        laravel::abort!(401, "Authentication required");
    };
    let current = current_workspace(&request)?;
    user.authorize(WorkspacePolicy::manage_coa, &current.workspace).await?;
    let payload: UpdateFinancialAccountPayload = parse_json(&request)?;

    let ws_id = current.workspace.id;
    let actor_id = Some(user.id as i64);
    let role = current.role;

    let input = UpdateFinancialAccountInput {
        account_id: payload.account_id,
        name: payload.name,
        institution_name: payload.institution_name,
        account_mask: payload.account_mask,
        currency_code: payload.currency_code,
        is_active: payload.is_active,
    };

    let res = with_workspace_context(ws_id, actor_id, role, async move |_ctx| {
        FinancialAccountService::update(ws_id, id, input).await
    })
    .await;

    let updated = map_domain_err(res)?;
    Ok(Json(json!({ "financial_account": updated })))
}

pub async fn index(auth: Auth<User>, inertia: Inertia, request: Request) -> laravel::Result<Response> {
    let Some(user) = auth.user().await? else {
        laravel::abort!(401, "Authentication required");
    };
    let current = current_workspace(&request)?;
    user.authorize(WorkspacePolicy::view, &current.workspace).await?;

    // The calendar year in which the shown business year starts.
    let requested_year = parse_query_year(request.uri().query()).unwrap_or_else(|| {
        let today = date_in_timezone(laravel::now().timestamp(), &current.workspace.timezone);
        i32::from(business_year(today, current.workspace.year_start_month()).0.year())
    });
    let is_inertia = wants_inertia_or_html(&request);
    let ws_id = current.workspace.id;
    let actor_id = Some(user.id as i64);
    let role = current.role;

    let (reconciliations, financial_accounts, live_balances, stats_map) =
        with_workspace_context(ws_id, actor_id, role, async move |_ctx| {
            let recs = ReconciliationService::list(ws_id, None).await?;
            let fas = FinancialAccountService::list(ws_id).await?;
            let stats = ReconciliationService::load_reconciliation_index_stats(ws_id).await?;
            let mut live: HashMap<Uuid, (Decimal, Decimal)> = HashMap::new();
            for r in &recs {
                if r.status == "in_progress"
                    && let Ok(detail) = ReconciliationService::get_detail(ws_id, r.id).await
                {
                    live.insert(r.id, (detail.cleared_balance, detail.difference));
                }
            }
            Ok((recs, fas, live, stats))
        })
        .await?;

    let fa_map: HashMap<Uuid, &crate::models::FinancialAccount> =
        financial_accounts.iter().map(|fa| (fa.id, fa)).collect();
    let rec_summaries: Vec<Value> = reconciliations
        .iter()
        .map(|r| {
            let fa = fa_map.get(&r.financial_account_id);
            let stats = stats_map.get(&r.id).cloned().unwrap_or_default();
            let (cleared, diff) = if let Some((c, d)) = live_balances.get(&r.id) {
                (c.clone(), d.clone())
            } else {
                let c = r.cleared_balance.clone().unwrap_or_else(|| r.beginning_balance.clone());
                let d = r.statement_ending_balance.clone() - c.clone();
                (c, d)
            };
            json!({
                "id": r.id,
                "financial_account_id": r.financial_account_id,
                "financial_account_name": fa.map(|f| f.name.as_str()).unwrap_or("Account"),
                "account_kind": fa.map(|f| f.account_kind.as_str()).unwrap_or("bank"),
                "currency_code": fa.map(|f| f.currency_code.as_str()).unwrap_or(&current.workspace.functional_currency),
                "statement_start_date": r.statement_start_date.to_string(),
                "statement_end_date": r.statement_end_date.to_string(),
                "statement_ending_balance": r.statement_ending_balance,
                "cleared_balance": cleared,
                "difference": diff,
                "status": r.status,
                "completed_at": r.completed_at.map(|t| t.to_string()),
                "statement_line_count": stats.statement_line_count,
                "matched_line_count": stats.matched_line_count,
                "unmatched_line_count": stats.unmatched_line_count,
                "has_statement_document": stats.has_statement_document,
            })
        })
        .collect();

    let fa_options: Vec<Value> = financial_accounts
        .iter()
        .filter(|fa| fa.is_active)
        .map(|fa| {
            json!({
                "id": fa.id,
                "account_id": fa.account_id,
                "name": fa.name,
                "institution_name": fa.institution_name,
                "account_mask": fa.account_mask,
                "account_kind": fa.account_kind,
                "currency_code": fa.currency_code,
            })
        })
        .collect();

    if is_inertia {
        let (ws_prop, rt_prop) = shared_workspace_props(&current);
        return Ok(inertia
            .render(
                "Reconciliations/Index",
                props! {
                    workspace => ws_prop,
                    realtime => rt_prop,
                    reconciliations => rec_summaries,
                    financialAccounts => fa_options,
                    year => requested_year,
                },
            )
            .into_response());
    }

    Ok(Json(json!({
        "reconciliations": rec_summaries,
        "financial_accounts": fa_options,
        "year": requested_year,
    }))
    .into_response())
}

pub async fn show(
    auth: Auth<User>,
    inertia: Inertia,
    Params(WorkspaceIdParam { id, .. }): Params<WorkspaceIdParam>,
    request: Request,
) -> laravel::Result<Response> {
    let Some(user) = auth.user().await? else {
        laravel::abort!(401, "Authentication required");
    };
    let current = current_workspace(&request)?;
    user.authorize(WorkspacePolicy::view, &current.workspace).await?;

    let is_inertia = wants_inertia_or_html(&request);
    let ws_id = current.workspace.id;
    let ws_currency = current.workspace.functional_currency.clone();
    let ws_currency_inner = ws_currency.clone();
    let actor_id = Some(user.id as i64);
    let role = current.role;

    #[derive(db::FromRow)]
    struct ReconLedgerRow {
        journal_line_id: Uuid,
        journal_id: Uuid,
        entry_number: String,
        entry_date: Date,
        description: String,
        reference: Option<String>,
        party_name: Option<String>,
        debit: Decimal,
        credit: Decimal,
        foreign_debit: Decimal,
        foreign_credit: Decimal,
    }

    #[derive(db::FromRow)]
    struct MatchedEntryRow {
        match_id: Uuid,
        status: String,
    }

    let res = with_workspace_context(ws_id, actor_id, role, async move |_ctx| {
        let detail = ReconciliationService::get_detail(ws_id, id).await?;
        let fa_id = detail.reconciliation.financial_account_id;
        let fa: crate::models::FinancialAccount = db::query!(
            "SELECT id, workspace_id, account_id, name, institution_name, account_mask,
                    account_kind, currency_code, is_active, created_at, updated_at
             FROM financial_accounts
             WHERE id = {fa_id} AND workspace_id = {ws_id}"
        )
        .select_one_as()
        .await?
        .ok_or_else(|| laravel::Error::msg("Financial account not found"))?;

        let acct_id = fa.account_id;
        let normal_balance: String =
            db::query!("SELECT normal_balance FROM accounts WHERE id = {acct_id} AND workspace_id = {ws_id}")
                .scalar()
                .await?
                .unwrap_or_else(|| "debit".into());

        let end_date = detail.reconciliation.statement_end_date;
        let rec_id = detail.reconciliation.id;
        let foreign_ccy_filter = (fa.currency_code != ws_currency_inner).then(|| fa.currency_code.clone());
        let is_cancelled = detail.reconciliation.status == "cancelled";
        let mut ledger_rows: Vec<ReconLedgerRow> = if is_cancelled {
            Vec::new()
        } else if let Some(ccy) = foreign_ccy_filter {
            db::query!(
                "SELECT jl.id AS journal_line_id,
                        jh.id AS journal_id,
                        jh.entry_number,
                        jh.entry_date,
                        COALESCE(NULLIF(jl.description, ''), jh.description) AS description,
                        jh.reference,
                        p.name AS party_name,
                        jl.debit,
                        jl.credit,
                        jl.foreign_debit,
                        jl.foreign_credit
                 FROM journal_lines jl
                 INNER JOIN journal_headers jh ON jh.id = jl.journal_header_id
                 LEFT JOIN parties p ON p.id = COALESCE(jl.party_id, jh.party_id)
                 LEFT JOIN reconciliation_matches rm ON rm.journal_line_id = jl.id
                 WHERE jl.workspace_id = {ws_id}
                   AND jl.account_id = {acct_id}
                   AND jl.currency_code = {ccy}
                   AND jh.status = 'posted'
                   AND jh.entry_date <= {end_date}
                   AND (rm.id IS NULL OR rm.reconciliation_id = {rec_id})
                   AND NOT EXISTS (
                       SELECT 1 FROM journal_headers successor
                       WHERE successor.workspace_id = {ws_id} AND successor.replaces_journal_id = jh.id AND successor.source <> 'system'
                   )
                   AND NOT EXISTS (
                       SELECT 1 FROM journal_headers successor
                       WHERE successor.workspace_id = {ws_id} AND successor.replaces_journal_id = jh.reverses_journal_id AND successor.source <> 'system'
                   )
                 ORDER BY jh.entry_date ASC, jh.entry_number ASC, jl.line_number ASC"
            )
            .select_as()
            .await?
        } else {
            db::query!(
                "SELECT jl.id AS journal_line_id,
                        jh.id AS journal_id,
                        jh.entry_number,
                        jh.entry_date,
                        COALESCE(NULLIF(jl.description, ''), jh.description) AS description,
                        jh.reference,
                        p.name AS party_name,
                        jl.debit,
                        jl.credit,
                        jl.foreign_debit,
                        jl.foreign_credit
                 FROM journal_lines jl
                 INNER JOIN journal_headers jh ON jh.id = jl.journal_header_id
                 LEFT JOIN parties p ON p.id = COALESCE(jl.party_id, jh.party_id)
                 LEFT JOIN reconciliation_matches rm ON rm.journal_line_id = jl.id
                 WHERE jl.workspace_id = {ws_id}
                   AND jl.account_id = {acct_id}
                   AND jh.status = 'posted'
                   AND jh.entry_date <= {end_date}
                   AND (rm.id IS NULL OR rm.reconciliation_id = {rec_id})
                   AND NOT EXISTS (
                       SELECT 1 FROM journal_headers successor
                       WHERE successor.workspace_id = {ws_id} AND successor.replaces_journal_id = jh.id AND successor.source <> 'system'
                   )
                   AND NOT EXISTS (
                       SELECT 1 FROM journal_headers successor
                       WHERE successor.workspace_id = {ws_id} AND successor.replaces_journal_id = jh.reverses_journal_id AND successor.source <> 'system'
                   )
                 ORDER BY jh.entry_date ASC, jh.entry_number ASC, jl.line_number ASC"
            )
            .select_as()
            .await?
        };

        let left_out = left_out_lines(ws_id, fa_id).await?;
        ledger_rows.retain(|row| !left_out.contains(&row.journal_line_id));

        let matched_entries: Vec<MatchedEntryRow> = db::query!(
            "SELECT rm.id AS match_id, jh.status
             FROM reconciliation_matches rm
             INNER JOIN journal_lines jl ON jl.id = rm.journal_line_id
             INNER JOIN journal_headers jh ON jh.id = jl.journal_header_id
             WHERE rm.workspace_id = {ws_id}
               AND rm.reconciliation_id = {rec_id}"
        )
        .select_as()
        .await?;

        let pages = ReconciliationService::list_statement_pages(ws_id, id).await?;
        let proof_pages = ReconciliationService::list_proof_pages(ws_id, id).await?;
        let statement_doc_version = ReconciliationService::statement_document_version(ws_id, id).await?;
        let comments = ReconciliationService::list_comments(ws_id, id).await?;
        let prior_history = ReconciliationService::load_prior_match_history(ws_id, id).await?;
        let previous_closing_balance = ReconciliationService::previous_closing_balance(
            ws_id,
            fa_id,
            detail.reconciliation.statement_start_date,
            Some(rec_id),
        )
        .await?;
        let cancelled_by = detail.reconciliation.cancelled_by;
        let cancelled_by_name: Option<String> = db::query!("SELECT name FROM users WHERE id = {cancelled_by}")
            .scalar()
            .await?;

        Ok((
            detail,
            fa,
            normal_balance,
            ledger_rows,
            matched_entries,
            pages,
            proof_pages,
            statement_doc_version,
            comments,
            prior_history,
            previous_closing_balance,
            cancelled_by_name,
        ))
    })
    .await;

    let (
        detail,
        fa,
        normal_balance,
        ledger_rows,
        matched_entries,
        pages,
        proof_pages,
        statement_doc_version,
        comments,
        prior_history,
        previous_closing_balance,
        cancelled_by_name,
    ) = map_domain_err(res)?;
    let entry_status_by_match: HashMap<Uuid, String> = matched_entries
        .into_iter()
        .map(|row| (row.match_id, row.status))
        .collect();
    let matches: Vec<Value> = detail
        .matches
        .iter()
        .map(|m| {
            let mut item = json!(m);
            item["entry_status"] = json!(entry_status_by_match.get(&m.id));
            item
        })
        .collect();
    let use_foreign = fa.currency_code != ws_currency;
    let ws_slug = &current.workspace.slug;
    let statement_page_image_urls: Vec<String> = pages
        .iter()
        .map(|p| {
            format!(
                "/w/{ws_slug}/reconciliations/{id}/statement-pages/{}?v={}",
                p.page_index, p.version
            )
        })
        .collect();
    let statement_preview_image_url = statement_page_image_urls.first().cloned();
    let statement_page_count = statement_page_image_urls.len();
    let statement_proof_pages: Vec<Value> = proof_pages
        .iter()
        .map(|page| {
            json!({
                "page_number": page.page_index + 1,
                "url": format!("/w/{ws_slug}/reconciliations/{id}/proof-pages/{}", page.id),
            })
        })
        .collect();
    let statement_document_url = statement_doc_version
        .as_deref()
        .or_else(|| pages.first().map(|p| p.version.as_str()))
        .map(|v| format!("/w/{ws_slug}/reconciliations/{id}/statement-document?v={v}"));
    let statement_line_bounding_boxes: Vec<Value> = detail
        .statement_lines
        .iter()
        .filter_map(|sl| {
            let bbox = sl.bbox.as_ref()?;
            Some(json!({
                "statement_line_id": sl.id,
                "bbox": bbox,
                "page": sl.page.unwrap_or(0),
                "label": sl.description,
                "amount": sl.amount,
            }))
        })
        .collect();

    let mut ledger_candidates = Vec::with_capacity(ledger_rows.len());
    let ledger_lines: Vec<Value> = ledger_rows
        .into_iter()
        .map(|row| {
            let (d, c) = if use_foreign {
                (row.foreign_debit, row.foreign_credit)
            } else {
                (row.debit, row.credit)
            };
            let signed = if normal_balance == "credit" {
                c.clone() - d.clone()
            } else {
                d.clone() - c.clone()
            };
            ledger_candidates.push(LedgerCandidate {
                journal_line_id: row.journal_line_id,
                entry_number: row.entry_number.clone(),
                entry_date: row.entry_date,
                description: row.description.clone(),
                reference: row.reference.clone(),
                party_name: row.party_name.clone(),
                signed_amount: round_to_minor_units(&signed, &fa.currency_code),
            });
            json!({
                "journal_line_id": row.journal_line_id,
                "journal_id": row.journal_id,
                "entry_number": row.entry_number,
                "entry_date": row.entry_date.to_string(),
                "description": row.description,
                "reference": row.reference,
                "party_name": row.party_name,
                "debit": d,
                "credit": c,
                "signed_amount": signed,
            })
        })
        .collect();

    let matched_stmt_ids: std::collections::HashSet<Uuid> =
        detail.matches.iter().map(|m| m.statement_line_id).collect();
    let matched_journal_ids: std::collections::HashSet<Uuid> =
        detail.matches.iter().map(|m| m.journal_line_id).collect();
    let match_suggestions = compute_match_suggestions(
        &fa.currency_code,
        &detail.statement_lines,
        &ledger_candidates,
        &matched_stmt_ids,
        &matched_journal_ids,
        &prior_history,
    );
    let exceptions = if detail.reconciliation.status == "cancelled" {
        Vec::new()
    } else {
        compute_exceptions(
            &fa,
            &detail.statement_lines,
            &ledger_candidates,
            &matched_stmt_ids,
            &matched_journal_ids,
        )
    };

    if is_inertia {
        let stmt_lines: Vec<Value> = detail
            .statement_lines
            .iter()
            .map(|sl| {
                let status = if sl.is_ignored {
                    "ignored"
                } else if matched_stmt_ids.contains(&sl.id) {
                    "matched"
                } else {
                    "unmatched"
                };
                json!({
                    "id": sl.id,
                    "reconciliation_id": sl.reconciliation_id,
                    "transaction_date": sl.transaction_date.to_string(),
                    "description": sl.description,
                    "reference": sl.reference,
                    "amount": sl.amount,
                    "external_id": sl.external_id,
                    "status": status,
                    "bbox": sl.bbox,
                    "page": sl.page,
                })
            })
            .collect();

        let rec = &detail.reconciliation;
        let reconciliation_prop = json!({
            "id": rec.id,
            "financial_account_id": rec.financial_account_id,
            "financial_account_name": fa.name,
            "account_kind": fa.account_kind,
            "currency_code": fa.currency_code,
            "statement_start_date": rec.statement_start_date.to_string(),
            "statement_end_date": rec.statement_end_date.to_string(),
            "opening_balance": rec.beginning_balance,
            "previous_closing_balance": previous_closing_balance,
            "statement_ending_balance": rec.statement_ending_balance,
            "cleared_balance": detail.cleared_balance,
            "difference": detail.difference,
            "status": rec.status,
            "completed_at": rec.completed_at.map(|t| t.to_string()),
            "cancelled_at": rec.cancelled_at.map(|t| t.to_string()),
            "cancelled_by_name": cancelled_by_name,
            "statement_lines": stmt_lines,
            "ledger_lines": ledger_lines,
            "matches": matches,
            "statement_preview_image_url": statement_preview_image_url,
            "statement_page_image_urls": statement_page_image_urls,
            "statement_page_count": statement_page_count,
            "statement_proof_pages": statement_proof_pages,
            "statement_document_url": statement_document_url,
            "statement_line_bounding_boxes": statement_line_bounding_boxes,
            "match_suggestions": match_suggestions,
            "exceptions": exceptions,
        });

        let (ws_prop, rt_prop) = shared_workspace_props(&current);
        return Ok(inertia
            .render(
                "Reconciliations/Show",
                props! {
                    workspace => ws_prop,
                    realtime => rt_prop,
                    reconciliation => reconciliation_prop,
                    comments => comments,
                },
            )
            .into_response());
    }

    let mut payload = json!(detail);
    payload["previous_closing_balance"] = json!(previous_closing_balance);
    payload["cancelled_by_name"] = json!(cancelled_by_name);
    payload["ledger_lines"] = Value::Array(ledger_lines);
    payload["matches"] = Value::Array(matches);
    payload["statement_preview_image_url"] = json!(statement_preview_image_url);
    payload["statement_page_image_urls"] = json!(statement_page_image_urls);
    payload["statement_page_count"] = json!(statement_page_count);
    payload["statement_proof_pages"] = json!(statement_proof_pages);
    payload["statement_document_url"] = json!(statement_document_url);
    payload["statement_line_bounding_boxes"] = json!(statement_line_bounding_boxes);
    payload["match_suggestions"] = json!(match_suggestions);
    payload["exceptions"] = json!(exceptions);
    payload["comments"] = json!(comments);
    Ok(Json(payload).into_response())
}

pub async fn store(auth: Auth<User>, request: Request) -> laravel::Result<(StatusCode, Json<Value>)> {
    let Some(user) = auth.user().await? else {
        laravel::abort!(401, "Authentication required");
    };
    let current = current_workspace(&request)?;
    user.authorize(WorkspacePolicy::reconcile, &current.workspace).await?;
    let payload: CreateReconciliationPayload = parse_json(&request)?;

    let start = map_domain_err(parse_date(&payload.statement_start_date, "statement_start_date"))?;
    let end = map_domain_err(parse_date(&payload.statement_end_date, "statement_end_date"))?;
    let beginning = match payload.beginning_balance.as_deref() {
        Some(raw) => Some(map_domain_err(parse_strict_decimal(raw))?),
        None => None,
    };
    let ending = map_domain_err(parse_strict_decimal(&payload.statement_ending_balance))?;

    let ws_id = current.workspace.id;
    let actor_id = Some(user.id as i64);
    let role = current.role;
    let input = CreateReconciliationInput {
        financial_account_id: payload.financial_account_id,
        statement_start_date: start,
        statement_end_date: end,
        beginning_balance: beginning,
        statement_ending_balance: ending,
    };

    let res = with_workspace_context(ws_id, actor_id, role, async move |_ctx| {
        ReconciliationService::create(ws_id, input).await
    })
    .await;

    let created = map_domain_err(res)?;
    Ok((StatusCode::CREATED, Json(json!({ "reconciliation": created }))))
}

pub async fn add_statement_lines(
    auth: Auth<User>,
    Params(WorkspaceIdParam { id, .. }): Params<WorkspaceIdParam>,
    request: Request,
) -> laravel::Result<(StatusCode, Json<ImportedStatementLines>)> {
    let Some(user) = auth.user().await? else {
        laravel::abort!(401, "Authentication required");
    };
    let current = current_workspace(&request)?;
    user.authorize(WorkspacePolicy::reconcile, &current.workspace).await?;
    let payload: AddStatementLinesPayload = parse_json(&request)?;
    let lines = payload.lines.into_iter().map(StatementLinePayload::read).collect();

    let ws_id = current.workspace.id;
    let actor_id = Some(user.id as i64);
    let role = current.role;

    let res = with_workspace_context(ws_id, actor_id, role, async move |_ctx| {
        ReconciliationService::import_statement_lines(ws_id, id, lines).await
    })
    .await;

    let imported = map_domain_err(res)?;
    let status = if imported.statement_lines.is_empty() {
        StatusCode::OK
    } else {
        StatusCode::CREATED
    };
    Ok((status, Json(imported)))
}

pub async fn match_line(
    auth: Auth<User>,
    Params(WorkspaceRecLineParam { id, line_id, .. }): Params<WorkspaceRecLineParam>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    let Some(user) = auth.user().await? else {
        laravel::abort!(401, "Authentication required");
    };
    let current = current_workspace(&request)?;
    user.authorize(WorkspacePolicy::reconcile, &current.workspace).await?;
    let payload: MatchLinePayload = parse_json(&request)?;

    let ws_id = current.workspace.id;
    let actor_id = user.id as i64;
    let role = current.role;

    let res = with_workspace_context(ws_id, Some(actor_id), role, async move |_ctx| {
        ReconciliationService::match_statement_line(ws_id, actor_id, id, line_id, payload.journal_line_ids).await
    })
    .await;

    let matches = map_domain_err(res)?;
    Ok(Json(json!({ "matches": matches })))
}

pub async fn unmatch_line(
    auth: Auth<User>,
    Params(WorkspaceRecLineParam { id, line_id, .. }): Params<WorkspaceRecLineParam>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    let Some(user) = auth.user().await? else {
        laravel::abort!(401, "Authentication required");
    };
    let current = current_workspace(&request)?;
    user.authorize(WorkspacePolicy::reconcile, &current.workspace).await?;

    let ws_id = current.workspace.id;
    let actor_id = user.id as i64;
    let role = current.role;

    let res = with_workspace_context(ws_id, Some(actor_id), role, async move |_ctx| {
        ReconciliationService::unmatch_statement_line(ws_id, actor_id, id, line_id).await
    })
    .await;

    let removed = map_domain_err(res)?;
    Ok(Json(json!({ "removed": removed })))
}

pub async fn ignore_line(
    auth: Auth<User>,
    Params(WorkspaceRecLineParam { id, line_id, .. }): Params<WorkspaceRecLineParam>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    let Some(user) = auth.user().await? else {
        laravel::abort!(401, "Authentication required");
    };
    let current = current_workspace(&request)?;
    user.authorize(WorkspacePolicy::reconcile, &current.workspace).await?;
    let payload: IgnoreLinePayload = parse_json(&request)?;

    let ws_id = current.workspace.id;
    let actor_id = user.id as i64;
    let role = current.role;

    let res = with_workspace_context(ws_id, Some(actor_id), role, async move |_ctx| {
        ReconciliationService::set_statement_line_ignored(ws_id, actor_id, id, line_id, payload.ignored).await
    })
    .await;

    let updated = map_domain_err(res)?;
    Ok(Json(json!({ "statement_line": updated })))
}

pub async fn finalize(
    auth: Auth<User>,
    Params(WorkspaceIdParam { id, .. }): Params<WorkspaceIdParam>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    let Some(user) = auth.user().await? else {
        laravel::abort!(401, "Authentication required");
    };
    let current = current_workspace(&request)?;
    user.authorize(WorkspacePolicy::close_periods, &current.workspace)
        .await?;

    let has_body = request
        .content()
        .is_some_and(|body| !body.iter().all(u8::is_ascii_whitespace));
    let payload: FinalizeReconciliationPayload = if has_body {
        parse_json(&request)?
    } else {
        FinalizeReconciliationPayload::default()
    };

    let ws_id = current.workspace.id;
    let actor_id = user.id as i64;
    let role = current.role;

    let res = with_workspace_context(ws_id, Some(actor_id), role, async move |_ctx| {
        ReconciliationService::finalize_with_opening_reason(ws_id, actor_id, id, payload.reason.as_deref()).await
    })
    .await;

    let finalized = map_domain_err(res)?;
    Ok(Json(json!({ "reconciliation": finalized })))
}

pub async fn reopen(
    auth: Auth<User>,
    Params(WorkspaceIdParam { id, .. }): Params<WorkspaceIdParam>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    let Some(user) = auth.user().await? else {
        laravel::abort!(401, "Authentication required");
    };
    let current = current_workspace(&request)?;
    user.authorize(WorkspacePolicy::close_periods, &current.workspace)
        .await?;
    let payload: ReopenReconciliationPayload = parse_json(&request)?;

    let ws_id = current.workspace.id;
    let actor_id = user.id as i64;
    let role = current.role;

    let res = with_workspace_context(ws_id, Some(actor_id), role, async move |_ctx| {
        let reopened = ReconciliationService::reopen(ws_id, actor_id, id, &payload.reason).await?;
        let later = ReconciliationService::later_finalized_period(ws_id, &reopened).await?;
        Ok((reopened, later))
    })
    .await;

    let (reopened, later) = map_domain_err(res)?;
    let warning = later.map(|(start, end)| {
        format!(
            "The later reconciliation {start} to {end} is finalized. If this closing balance changes, \
             its opening balance no longer agrees with it."
        )
    });
    Ok(Json(json!({ "reconciliation": reopened, "warning": warning })))
}

pub async fn statement_page(
    auth: Auth<User>,
    Params(WorkspaceRecPageParam { id, page, .. }): Params<WorkspaceRecPageParam>,
    request: Request,
) -> laravel::Result<Response> {
    let Some(user) = auth.user().await? else {
        laravel::abort!(401, "Authentication required");
    };
    let current = current_workspace(&request)?;
    user.authorize(WorkspacePolicy::view, &current.workspace).await?;

    if page < 0 {
        laravel::abort!(404, "Statement page not found");
    }

    let ws_id = current.workspace.id;
    let actor_id = Some(user.id as i64);
    let role = current.role;

    let maybe_page = with_workspace_context(ws_id, actor_id, role, async move |_ctx| {
        ReconciliationService::get_statement_page(ws_id, id, page).await
    })
    .await?;

    let Some(page_img) = maybe_page else {
        laravel::abort!(404, "Statement page not found");
    };

    Ok(statement_page_response(page_img))
}

pub(super) fn statement_page_response(page: StatementPageImage) -> Response {
    let response = Response::new(page.image_data)
        .with_status(StatusCode::OK)
        .with_header("content-type", page.content_type.as_str())
        .with_header("cache-control", "private, no-store")
        .with_header("x-content-type-options", "nosniff");

    if page.content_type.starts_with("image/svg") {
        return response.with_header(
            "content-security-policy",
            "default-src 'none'; style-src 'unsafe-inline'; sandbox",
        );
    }
    response
}

pub async fn statement_document(
    auth: Auth<User>,
    Params(WorkspaceIdParam { id, .. }): Params<WorkspaceIdParam>,
    request: Request,
) -> laravel::Result<Response> {
    let Some(user) = auth.user().await? else {
        laravel::abort!(401, "Authentication required");
    };
    let current = current_workspace(&request)?;
    user.authorize(WorkspacePolicy::view, &current.workspace).await?;

    let ws_id = current.workspace.id;
    let ws_slug = current.workspace.slug.clone();
    let actor_id = Some(user.id as i64);
    let role = current.role;

    let (uploaded_doc, page_indices) = with_workspace_context(ws_id, actor_id, role, async move |_ctx| {
        let doc = ReconciliationService::get_statement_document(ws_id, id).await?;
        let pages = if doc.is_none() {
            ReconciliationService::list_statement_page_indices(ws_id, id).await?
        } else {
            Vec::new()
        };
        Ok((doc, pages))
    })
    .await?;

    if let Some(doc) = uploaded_doc {
        let safe_name = sanitize_header_filename(&doc.filename);
        let disposition = format!("inline; filename=\"{safe_name}\"");
        let mut response = Response::new(doc.file_data)
            .with_status(StatusCode::OK)
            .with_header("content-type", doc.content_type.as_str())
            .with_header("content-disposition", disposition.as_str())
            .with_header("cache-control", "private, no-store")
            .with_header("x-content-type-options", "nosniff");
        if doc.content_type.starts_with("image/svg") {
            response = response.with_header(
                "content-security-policy",
                "default-src 'none'; style-src 'unsafe-inline'; sandbox",
            );
        }
        return Ok(response);
    }

    if page_indices.is_empty() {
        laravel::abort!(404, "Statement document not found");
    }

    let imgs: String = page_indices
        .iter()
        .map(|p| {
            format!(
                r#"<div class="page"><img src="/w/{ws_slug}/reconciliations/{id}/statement-pages/{p}" alt="Statement page {}" /></div>"#,
                p + 1
            )
        })
        .collect::<Vec<_>>()
        .join("\n");

    let html = format!(
        r#"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8" />
<title>Bank Statement</title>
<style>
  body {{ margin: 0; padding: 24px; background: #0f172a; font-family: system-ui, sans-serif; display: flex; flex-direction: column; align-items: center; gap: 24px; }}
  .page {{ background: #fff; box-shadow: 0 12px 32px rgba(0,0,0,0.35); max-width: 900px; width: 100%; border-radius: 6px; overflow: hidden; }}
  .page img {{ display: block; width: 100%; height: auto; }}
</style>
</head>
<body>
{imgs}
</body>
</html>"#
    );

    Ok(Response::new(html)
        .with_status(StatusCode::OK)
        .with_header("content-type", "text/html; charset=utf-8")
        .with_header("cache-control", "private, no-store")
        .with_header("x-content-type-options", "nosniff"))
}

pub async fn upload_statement_document(
    auth: Auth<User>,
    Params(WorkspaceIdParam { id, .. }): Params<WorkspaceIdParam>,
    input: ValidRequest<UploadStatementForm>,
) -> laravel::Result<Response> {
    let Some(user) = auth.user().await? else {
        laravel::abort!(401, "Authentication required");
    };
    let (form, request) = input.into_parts();
    let current = current_workspace(&request)?;
    user.authorize(WorkspacePolicy::reconcile, &current.workspace).await?;

    let (raw_filename, declared_ct, bytes) = if let Some(uploaded) = form.file {
        if uploaded.size() as usize > MAX_STATEMENT_UPLOAD_BYTES {
            laravel::abort!(422, "Statement file exceeds maximum allowed size of 15 MB");
        }
        let bytes = uploaded
            .bytes()
            .await
            .map_err(|e| laravel::Error::msg(format!("Failed to read uploaded file: {e}")))?;
        let name = if uploaded.client_name().trim().is_empty() {
            "statement".to_string()
        } else {
            uploaded.client_name().to_string()
        };
        let ct = uploaded
            .content_type()
            .or_else(|| uploaded.client_content_type())
            .map(ToString::to_string);
        (name, ct, bytes)
    } else if let Some(b64) = form.data_base64 {
        let trimmed = b64.trim();
        let payload = trimmed.split_once(";base64,").map_or(trimmed, |(_, rest)| rest);
        let non_ws_len = payload.bytes().filter(|b| !b.is_ascii_whitespace()).count();
        if non_ws_len > MAX_STATEMENT_BASE64_BYTES {
            laravel::abort!(422, "Statement file exceeds maximum allowed size of 15 MB");
        }
        let bytes = decode_base64(payload)?;
        let name = form
            .filename
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "statement".to_string());
        (name, form.content_type, bytes)
    } else {
        laravel::abort!(
            422,
            "Provide a statement file via multipart 'file' or JSON 'data_base64'"
        );
    };

    if bytes.is_empty() {
        laravel::abort!(422, "Uploaded statement file cannot be empty");
    }
    if bytes.len() > MAX_STATEMENT_UPLOAD_BYTES {
        laravel::abort!(422, "Statement file exceeds maximum allowed size of 15 MB");
    }

    let detected_ct = detect_allowed_statement_mime(&bytes, declared_ct.as_deref())?;
    let safe_filename = sanitize_header_filename(&raw_filename);

    let rendered_pages: Vec<(String, Vec<u8>)> = if detected_ct.starts_with("image/") {
        vec![(detected_ct.to_string(), bytes.clone())]
    } else {
        Vec::new()
    };

    let ws_id = current.workspace.id;
    let ws_slug = current.workspace.slug.clone();
    let actor_id = user.id as i64;
    let role = current.role;

    let res = with_workspace_context(ws_id, Some(actor_id), role, async move |_ctx| {
        let meta = ReconciliationService::upsert_statement_document(
            ws_id,
            actor_id,
            StatementDocumentInput::new(id, safe_filename, detected_ct.to_string(), bytes, rendered_pages),
        )
        .await?;
        let pages = ReconciliationService::list_statement_pages(ws_id, id).await?;
        let doc_version = ReconciliationService::statement_document_version(ws_id, id).await?;
        Ok((meta, pages, doc_version))
    })
    .await;

    let (meta, pages, doc_version) = map_domain_err(res)?;

    if request.headers().contains_key("x-inertia") {
        let location = format!("/w/{ws_slug}/reconciliations/{id}");
        return Ok((StatusCode::SEE_OTHER, [(header::LOCATION, location)]).into_response());
    }

    let page_urls: Vec<String> = pages
        .iter()
        .map(|p| {
            format!(
                "/w/{ws_slug}/reconciliations/{id}/statement-pages/{}?v={}",
                p.page_index, p.version
            )
        })
        .collect();
    let preview_url = page_urls.first().cloned();
    let doc_url = match doc_version {
        Some(v) => format!("/w/{ws_slug}/reconciliations/{id}/statement-document?v={v}"),
        None => format!("/w/{ws_slug}/reconciliations/{id}/statement-document"),
    };

    Ok(Json(json!({
        "document": meta,
        "statement_document_url": doc_url,
        "statement_preview_image_url": preview_url,
        "statement_page_image_urls": page_urls,
        "statement_page_count": meta.page_count,
    }))
    .into_response())
}

pub async fn remove_statement_document(
    auth: Auth<User>,
    Params(WorkspaceIdParam { id, .. }): Params<WorkspaceIdParam>,
    request: Request,
) -> laravel::Result<Response> {
    let Some(user) = auth.user().await? else {
        laravel::abort!(401, "Authentication required");
    };
    let current = current_workspace(&request)?;
    user.authorize(WorkspacePolicy::reconcile, &current.workspace).await?;

    let clear_lines = request.uri().query().is_some_and(|q| {
        q.split('&')
            .any(|pair| matches!(pair.split_once('='), Some(("clear_lines", "true" | "1"))))
    });

    let ws_id = current.workspace.id;
    let ws_slug = current.workspace.slug.clone();
    let actor_id = user.id as i64;
    let role = current.role;

    let res = with_workspace_context(ws_id, Some(actor_id), role, async move |_ctx| {
        ReconciliationService::remove_statement_document(ws_id, actor_id, id, clear_lines).await
    })
    .await;

    let cleared_lines = map_domain_err(res)?;

    if request.headers().contains_key("x-inertia") {
        let location = format!("/w/{ws_slug}/reconciliations/{id}");
        return Ok((StatusCode::SEE_OTHER, [(header::LOCATION, location)]).into_response());
    }

    Ok(Json(json!({
        "removed": true,
        "cleared_lines": cleared_lines,
    }))
    .into_response())
}

pub async fn update(
    auth: Auth<User>,
    Params(WorkspaceIdParam { id, .. }): Params<WorkspaceIdParam>,
    request: Request,
) -> laravel::Result<Response> {
    let Some(user) = auth.user().await? else {
        laravel::abort!(401, "Authentication required");
    };
    let current = current_workspace(&request)?;
    user.authorize(WorkspacePolicy::reconcile, &current.workspace).await?;

    let body: Value = parse_json(&request)?;
    let Some(obj) = body.as_object() else {
        laravel::abort!(422, "Request body must be a JSON object");
    };

    let statement_start_date = match obj.get("statement_start_date") {
        Some(Value::String(s)) => Some(map_domain_err(parse_date(s, "statement_start_date"))?),
        Some(Value::Null) | None => None,
        Some(_) => laravel::abort!(422, "statement_start_date must be a YYYY-MM-DD string"),
    };
    let statement_end_date = match obj.get("statement_end_date") {
        Some(Value::String(s)) => Some(map_domain_err(parse_date(s, "statement_end_date"))?),
        Some(Value::Null) | None => None,
        Some(_) => laravel::abort!(422, "statement_end_date must be a YYYY-MM-DD string"),
    };
    let beginning_balance = match obj.get("beginning_balance") {
        None => None,
        Some(Value::Null) => Some(None),
        Some(Value::String(s)) if s.trim().is_empty() => Some(None),
        Some(Value::String(s)) => Some(Some(map_domain_err(parse_strict_decimal(s))?)),
        Some(_) => laravel::abort!(422, "beginning_balance must be a decimal string or null"),
    };
    let statement_ending_balance = match obj.get("statement_ending_balance") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => Some(map_domain_err(parse_strict_decimal(s))?),
        Some(_) => laravel::abort!(422, "statement_ending_balance must be a decimal string"),
    };

    let ws_id = current.workspace.id;
    let ws_slug = current.workspace.slug.clone();
    let actor_id = user.id as i64;
    let role = current.role;

    let res = with_workspace_context(ws_id, Some(actor_id), role, async move |_ctx| {
        ReconciliationService::reconfigure(
            ws_id,
            actor_id,
            id,
            ReconfigureReconciliationInput {
                statement_start_date,
                statement_end_date,
                beginning_balance,
                statement_ending_balance,
            },
        )
        .await
    })
    .await;

    let updated = map_domain_err(res)?;

    if request.headers().contains_key("x-inertia") {
        let location = format!("/w/{ws_slug}/reconciliations/{id}");
        return Ok((StatusCode::SEE_OTHER, [(header::LOCATION, location)]).into_response());
    }

    Ok(Json(json!({ "reconciliation": updated })).into_response())
}

pub async fn comments_index(
    auth: Auth<User>,
    Params(WorkspaceIdParam { id, .. }): Params<WorkspaceIdParam>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    let Some(user) = auth.user().await? else {
        laravel::abort!(401, "Authentication required");
    };
    let current = current_workspace(&request)?;
    user.authorize(WorkspacePolicy::view, &current.workspace).await?;

    let ws_id = current.workspace.id;
    let actor_id = Some(user.id as i64);
    let role = current.role;

    let res = with_workspace_context(ws_id, actor_id, role, async move |_ctx| {
        ReconciliationService::list_comments(ws_id, id).await
    })
    .await;

    let comments = map_domain_err(res)?;
    Ok(Json(json!({ "comments": comments })))
}

pub async fn comments_store(
    auth: Auth<User>,
    Params(WorkspaceIdParam { id, .. }): Params<WorkspaceIdParam>,
    request: Request,
) -> laravel::Result<Response> {
    let Some(user) = auth.user().await? else {
        laravel::abort!(401, "Authentication required");
    };
    let current = current_workspace(&request)?;
    user.authorize(WorkspacePolicy::reconcile, &current.workspace).await?;

    let payload: CreateCommentPayload = parse_json(&request)?;
    let ws_id = current.workspace.id;
    let ws_slug = current.workspace.slug.clone();
    let actor_id = user.id as i64;
    let role = current.role;

    let res = with_workspace_context(ws_id, Some(actor_id), role, async move |_ctx| {
        ReconciliationService::add_comment(ws_id, id, actor_id, &payload.body, payload.statement_line_id).await
    })
    .await;

    let comment = map_domain_err(res)?;

    if request.headers().contains_key("x-inertia") {
        let location = format!("/w/{ws_slug}/reconciliations/{id}");
        return Ok((StatusCode::SEE_OTHER, [(header::LOCATION, location)]).into_response());
    }

    Ok((StatusCode::CREATED, Json(json!({ "comment": comment }))).into_response())
}

pub async fn comments_destroy(
    auth: Auth<User>,
    Params(WorkspaceRecCommentParam { id, comment_id, .. }): Params<WorkspaceRecCommentParam>,
    request: Request,
) -> laravel::Result<Response> {
    let Some(user) = auth.user().await? else {
        laravel::abort!(401, "Authentication required");
    };
    let current = current_workspace(&request)?;
    user.authorize(WorkspacePolicy::reconcile, &current.workspace).await?;

    let can_delete_any = matches!(current.role, WorkspaceRole::Owner | WorkspaceRole::Admin);
    let ws_id = current.workspace.id;
    let ws_slug = current.workspace.slug.clone();
    let actor_id = user.id as i64;
    let role = current.role;

    let res = with_workspace_context(ws_id, Some(actor_id), role, async move |_ctx| {
        ReconciliationService::delete_comment(ws_id, id, comment_id, actor_id, can_delete_any).await
    })
    .await;

    let deleted = match res {
        Ok(val) => val,
        Err(err) if err.to_string().contains("Only the comment author") => {
            laravel::abort!(403, "{err}");
        }
        Err(err) => return map_domain_err(Err(err)),
    };

    if !deleted {
        laravel::abort!(404, "Comment not found");
    }

    if request.headers().contains_key("x-inertia") {
        let location = format!("/w/{ws_slug}/reconciliations/{id}");
        return Ok((StatusCode::SEE_OTHER, [(header::LOCATION, location)]).into_response());
    }

    Ok(Json(json!({ "deleted": true })).into_response())
}

fn sanitize_header_filename(raw: &str) -> String {
    let base = raw.rsplit(['/', '\\']).next().unwrap_or("statement");
    let cleaned: String = base
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ' '))
        .take(120)
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() || trimmed == "." || trimmed == ".." {
        "statement".to_string()
    } else {
        trimmed.to_string()
    }
}

fn detect_allowed_statement_mime(bytes: &[u8], declared: Option<&str>) -> laravel::Result<&'static str> {
    if bytes.starts_with(b"%PDF-") {
        return Ok("application/pdf");
    }
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Ok("image/png");
    }
    if bytes.len() >= 3 && bytes[0] == 0xFF && bytes[1] == 0xD8 && bytes[2] == 0xFF {
        return Ok("image/jpeg");
    }
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Ok("image/webp");
    }
    if let Ok(text) = std::str::from_utf8(bytes) {
        let lower = text.trim_start().to_ascii_lowercase();
        if (lower.starts_with("<svg") || (lower.starts_with("<?xml") && lower.contains("<svg")))
            && !lower.contains("<script")
            && !lower.contains("javascript:")
        {
            return Ok("image/svg+xml");
        }
    }
    let hint = declared.unwrap_or("unknown");
    laravel::abort!(
        422,
        "Unsupported statement file type ({hint}); allowed formats are PDF, PNG, JPEG, WebP, and SVG"
    );
}

fn decode_base64(input: &str) -> laravel::Result<Vec<u8>> {
    let trimmed = input.trim();
    let payload = trimmed.split_once(";base64,").map_or(trimmed, |(_, rest)| rest);
    let clean: Vec<u8> = payload.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    if clean.is_empty() || !clean.len().is_multiple_of(4) {
        laravel::abort!(422, "Invalid base64 payload");
    }
    let mut out = Vec::with_capacity((clean.len() / 4) * 3);
    for chunk in clean.as_chunks::<4>().0 {
        let mut vals = [0u8; 4];
        let mut pad = 0usize;
        for (i, &b) in chunk.iter().enumerate() {
            vals[i] = match b {
                b'A'..=b'Z' => b - b'A',
                b'a'..=b'z' => b - b'a' + 26,
                b'0'..=b'9' => b - b'0' + 52,
                b'+' => 62,
                b'/' => 63,
                b'=' if i >= 2 => {
                    pad += 1;
                    0
                }
                _ => laravel::abort!(422, "Invalid base64 character"),
            };
        }
        out.push((vals[0] << 2) | (vals[1] >> 4));
        if pad < 2 {
            out.push((vals[1] << 4) | (vals[2] >> 2));
        }
        if pad == 0 {
            out.push((vals[2] << 6) | vals[3]);
        }
    }
    Ok(out)
}

fn parse_query_year(query: Option<&str>) -> Option<i32> {
    let q = query?;
    for pair in q.split('&') {
        if let Some((k, v)) = pair.split_once('=')
            && k == "year"
            && let Ok(y) = v.trim().parse::<i32>()
            && (2000..=2099).contains(&y)
        {
            return Some(y);
        }
    }
    None
}

#[derive(Deserialize)]
struct AutoMatchPairPayload {
    statement_line_id: Uuid,
    journal_line_id: Uuid,
}

#[derive(Deserialize, Default)]
struct AutoMatchPayload {
    #[serde(default)]
    pairs: Option<Vec<AutoMatchPairPayload>>,
    #[serde(default)]
    min_confidence: Option<String>,
}

#[derive(Deserialize, Validate)]
#[validate(authenticated)]
pub struct SmartUploadForm {
    #[serde(default)]
    file: Option<UploadedFile>,
    #[serde(default)]
    filename: Option<String>,
    #[serde(default)]
    content_type: Option<String>,
    #[serde(default)]
    data_base64: Option<String>,
    #[serde(default)]
    commit: Option<bool>,
    #[serde(default)]
    financial_account_id: Option<String>,
    #[serde(default)]
    statement_start_date: Option<String>,
    #[serde(default)]
    statement_end_date: Option<String>,
    #[serde(default)]
    statement_ending_balance: Option<String>,
    #[serde(default)]
    auto_match: Option<bool>,
    #[serde(default)]
    extraction_id: Option<String>,
    #[serde(default)]
    force_re_read: Option<bool>,
}

async fn load_ledger_candidates_for_reconciliation(
    ws_id: Uuid,
    ws_currency: &str,
    rec_id: Uuid,
) -> laravel::Result<Vec<LedgerCandidate>> {
    #[derive(db::FromRow)]
    struct CandidateRow {
        journal_line_id: Uuid,
        entry_number: String,
        entry_date: Date,
        description: String,
        reference: Option<String>,
        party_name: Option<String>,
        debit: Decimal,
        credit: Decimal,
        foreign_debit: Decimal,
        foreign_credit: Decimal,
    }

    let detail = ReconciliationService::get_detail(ws_id, rec_id).await?;
    let fa_id = detail.reconciliation.financial_account_id;
    let fa: crate::models::FinancialAccount = db::query!(
        "SELECT id, workspace_id, account_id, name, institution_name, account_mask,
                account_kind, currency_code, is_active, created_at, updated_at
         FROM financial_accounts
         WHERE id = {fa_id} AND workspace_id = {ws_id}"
    )
    .select_one_as()
    .await?
    .ok_or_else(|| laravel::Error::msg("Financial account not found"))?;

    let acct_id = fa.account_id;
    let normal_balance: String =
        db::query!("SELECT normal_balance FROM accounts WHERE id = {acct_id} AND workspace_id = {ws_id}")
            .scalar()
            .await?
            .unwrap_or_else(|| "debit".into());

    let end_date = detail.reconciliation.statement_end_date;
    let oldest_date = detail
        .reconciliation
        .statement_start_date
        .saturating_sub(AUTO_MATCH_DAYS.days());
    let use_foreign = fa.currency_code != ws_currency;
    let rows: Vec<CandidateRow> = if use_foreign {
        let ccy = fa.currency_code.clone();
        db::query!(
            "SELECT jl.id AS journal_line_id,
                    jh.entry_number,
                    jh.entry_date,
                    COALESCE(NULLIF(jl.description, ''), jh.description) AS description,
                    jh.reference,
                    p.name AS party_name,
                    jl.debit,
                    jl.credit,
                    jl.foreign_debit,
                    jl.foreign_credit
             FROM journal_lines jl
             INNER JOIN journal_headers jh ON jh.id = jl.journal_header_id
             LEFT JOIN parties p ON p.id = COALESCE(jl.party_id, jh.party_id)
             LEFT JOIN reconciliation_matches rm ON rm.journal_line_id = jl.id
             WHERE jl.workspace_id = {ws_id}
               AND jl.account_id = {acct_id}
               AND jl.currency_code = {ccy}
               AND jh.status = 'posted'
               AND jh.entry_date BETWEEN {oldest_date} AND {end_date}
               AND (rm.id IS NULL OR rm.reconciliation_id = {rec_id})
               AND NOT EXISTS (
                   SELECT 1 FROM journal_headers successor
                   WHERE successor.workspace_id = {ws_id} AND successor.replaces_journal_id = jh.id AND successor.source <> 'system'
               )
               AND NOT EXISTS (
                   SELECT 1 FROM journal_headers successor
                   WHERE successor.workspace_id = {ws_id} AND successor.replaces_journal_id = jh.reverses_journal_id AND successor.source <> 'system'
               )
             ORDER BY jh.entry_date ASC, jh.entry_number ASC, jl.line_number ASC"
        )
        .select_as()
        .await?
    } else {
        db::query!(
            "SELECT jl.id AS journal_line_id,
                    jh.entry_number,
                    jh.entry_date,
                    COALESCE(NULLIF(jl.description, ''), jh.description) AS description,
                    jh.reference,
                    p.name AS party_name,
                    jl.debit,
                    jl.credit,
                    jl.foreign_debit,
                    jl.foreign_credit
             FROM journal_lines jl
             INNER JOIN journal_headers jh ON jh.id = jl.journal_header_id
             LEFT JOIN parties p ON p.id = COALESCE(jl.party_id, jh.party_id)
             LEFT JOIN reconciliation_matches rm ON rm.journal_line_id = jl.id
             WHERE jl.workspace_id = {ws_id}
               AND jl.account_id = {acct_id}
               AND jh.status = 'posted'
               AND jh.entry_date BETWEEN {oldest_date} AND {end_date}
               AND (rm.id IS NULL OR rm.reconciliation_id = {rec_id})
               AND NOT EXISTS (
                   SELECT 1 FROM journal_headers successor
                   WHERE successor.workspace_id = {ws_id} AND successor.replaces_journal_id = jh.id AND successor.source <> 'system'
               )
               AND NOT EXISTS (
                   SELECT 1 FROM journal_headers successor
                   WHERE successor.workspace_id = {ws_id} AND successor.replaces_journal_id = jh.reverses_journal_id AND successor.source <> 'system'
               )
             ORDER BY jh.entry_date ASC, jh.entry_number ASC, jl.line_number ASC"
        )
        .select_as()
        .await?
    };

    let left_out = left_out_lines(ws_id, fa_id).await?;
    Ok(rows
        .into_iter()
        .filter(|row| !left_out.contains(&row.journal_line_id))
        .map(|row| {
            let (d, c) = if use_foreign {
                (row.foreign_debit, row.foreign_credit)
            } else {
                (row.debit, row.credit)
            };
            let signed_amount = round_to_minor_units(
                &if normal_balance == "credit" { c - d } else { d - c },
                &fa.currency_code,
            );
            LedgerCandidate {
                journal_line_id: row.journal_line_id,
                entry_number: row.entry_number,
                entry_date: row.entry_date,
                description: row.description,
                reference: row.reference,
                party_name: row.party_name,
                signed_amount,
            }
        })
        .collect())
}

pub async fn auto_match(
    auth: Auth<User>,
    Params(params): Params<WorkspaceIdParam>,
    request: Request,
) -> laravel::Result<Response> {
    let Some(user) = auth.user().await? else {
        laravel::abort!(401, "Authentication required");
    };
    let current = current_workspace(&request)?;
    user.authorize(WorkspacePolicy::reconcile, &current.workspace).await?;

    let is_inertia = request.headers().contains_key("x-inertia");
    let raw_body = request.content().map(|b| b.as_ref()).unwrap_or(&[]);
    let payload: AutoMatchPayload = if raw_body.iter().all(u8::is_ascii_whitespace) {
        AutoMatchPayload::default()
    } else {
        crate::http::json::require_json_content_type(&request)?;
        match serde_json::from_slice::<Value>(raw_body) {
            Ok(Value::Null) => AutoMatchPayload::default(),
            Ok(val) => match serde_json::from_value(val) {
                Ok(p) => p,
                Err(e) => laravel::abort!(422, "Invalid request payload: {e}"),
            },
            Err(e) => laravel::abort!(422, "Invalid JSON request body: {e}"),
        }
    };

    let min_confidence = match payload.min_confidence.as_deref().unwrap_or("exact") {
        "exact" => "exact".to_string(),
        "high" => "high".to_string(),
        other => laravel::abort!(422, "Invalid min_confidence '{other}'; expected 'exact' or 'high'"),
    };
    let explicit_pairs = payload.pairs.map(|ps| {
        ps.into_iter()
            .map(|p| (p.statement_line_id, p.journal_line_id))
            .collect::<Vec<_>>()
    });

    let ws_id = current.workspace.id;
    let ws_currency = current.workspace.functional_currency.clone();
    let actor_id = user.id as i64;
    let role = current.role;
    let rec_id = params.id;

    let res = with_workspace_context(ws_id, Some(actor_id), role, async move |_ctx| {
        let candidates = load_ledger_candidates_for_reconciliation(ws_id, &ws_currency, rec_id).await?;
        ReconciliationService::auto_match(ws_id, actor_id, rec_id, explicit_pairs, &min_confidence, &candidates).await
    })
    .await;

    let result = map_domain_err(res)?;
    if is_inertia {
        return Ok(
            laravel::http::Redirect::to(format!("/w/{}/reconciliations/{rec_id}", current.workspace.slug))
                .with_status(StatusCode::SEE_OTHER)
                .into_response(),
        );
    }

    Ok(Json(json!({
        "matched_count": result.matched_count,
        "skipped_count": result.skipped_count,
        "matches": result.matches,
    }))
    .into_response())
}

#[derive(db::FromRow)]
struct StoredExtractionRow {
    filename: String,
    content_type: String,
    file_sha256: String,
    file_data: Option<Vec<u8>>,
    status: String,
    result: Option<db::Json<StatementExtraction>>,
    reconciliation_id: Option<Uuid>,
}

#[derive(db::FromRow)]
struct StoredExtractionPageRow {
    png: Option<Vec<u8>>,
}

#[derive(db::FromRow)]
struct LinkedReconciliationRow {
    financial_account_id: Uuid,
    account_name: String,
    account_kind: String,
    status: String,
    statement_start_date: Date,
    statement_end_date: Date,
}

impl LinkedReconciliationRow {
    /// The rule by which `find_reconciliation_for_period` picks a reconciliation for a new statement.
    fn covers(&self, start: Date, end: Date) -> bool {
        (start, end) == (self.statement_start_date, self.statement_end_date)
            || (start < self.statement_end_date && end > self.statement_start_date)
    }
}

struct ExtractionCommitOutcome {
    reconciliation_id: Uuid,
    created: bool,
    lines_added: usize,
    auto_result: crate::accounting::AutoMatchResult,
    extraction: Option<StatementExtraction>,
}

struct ExtractionCommitInput {
    ws_id: Uuid,
    ws_slug: String,
    ws_currency: String,
    actor_id: i64,
    role: WorkspaceRole,
    extraction_id: Uuid,
    override_fa_raw: Option<String>,
    override_start_raw: Option<String>,
    override_end_raw: Option<String>,
    override_ending_raw: Option<String>,
    auto_match: Option<bool>,
    is_inertia: bool,
}

enum ExtractionCommitRejection {
    NotFound,
    Processing,
    Rejected(String),
    Failed(String),
    Invalid(String),
    AlreadyImported { reconciliation_id: Uuid, message: String },
}

/// The lines of a read as they are stored in an account of this kind.
fn printed_lines(extraction: &StatementExtraction, account_kind: &str) -> laravel::Result<Vec<PrintedLine>> {
    (0..)
        .zip(&extraction.lines)
        .map(|(index, line)| {
            Ok(PrintedLine {
                index,
                transaction_date: line.transaction_date,
                description: line.description.clone(),
                amount: statement_line_amount(account_kind, parse_strict_decimal(&line.amount)?),
            })
        })
        .collect()
}

/// How many of the first `read_lines` lines of a read a reconciliation has neither from this read nor from another read of the file.
async fn missing_statement_lines(
    ws_id: Uuid,
    rec_id: Uuid,
    extraction_id: Uuid,
    read_lines: usize,
    added: &BTreeMap<i32, AddedLine>,
) -> laravel::Result<usize> {
    let present: Vec<String> = db::query!(
        "SELECT external_id FROM statement_lines
         WHERE workspace_id = {ws_id} AND reconciliation_id = {rec_id} AND external_id IS NOT NULL"
    )
    .select_as()
    .await?;
    let present: HashSet<String> = present.into_iter().collect();
    Ok((0..)
        .take(read_lines)
        .filter(|index| {
            !present.contains(&format!("extraction:{extraction_id}:line:{index}"))
                && added.get(index).is_none_or(|line| line.reconciliation_id != rec_id)
        })
        .count())
}

async fn commit_extraction_upload(input: ExtractionCommitInput) -> laravel::Result<Response> {
    let ExtractionCommitInput {
        ws_id,
        ws_slug,
        ws_currency,
        actor_id,
        role,
        extraction_id,
        override_fa_raw,
        override_start_raw,
        override_end_raw,
        override_ending_raw,
        auto_match,
        is_inertia,
    } = input;
    let override_fa_id: Option<Uuid> = match override_fa_raw.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(raw) => match Uuid::parse_str(raw) {
            Ok(id) => Some(id),
            Err(_) => laravel::abort!(422, "Invalid financial_account_id '{raw}'"),
        },
        None => None,
    };
    let override_start: Option<Date> = match override_start_raw.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(raw) => Some(parse_date(raw, "statement_start_date")?),
        None => None,
    };
    let override_end: Option<Date> = match override_end_raw.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(raw) => Some(parse_date(raw, "statement_end_date")?),
        None => None,
    };
    let override_ending_balance: Option<Decimal> =
        match override_ending_raw.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            Some(raw) => Some(map_domain_err(parse_strict_decimal(raw))?),
            None => None,
        };

    let commit_res = with_workspace_context(ws_id, Some(actor_id), role, async move |_ctx| {
        assert_operational_write_allowed(ws_id).await?;
        let stored: Option<StoredExtractionRow> = db::query!(
            "SELECT filename, content_type, file_sha256, file_data, status, result, reconciliation_id
             FROM statement_extractions
             WHERE workspace_id = {ws_id} AND id = {extraction_id}
             FOR UPDATE"
        )
        .select_one_as()
        .await?;
        let Some(stored) = stored else {
            return Ok(Err(ExtractionCommitRejection::NotFound));
        };
        let StoredExtractionRow {
            filename,
            content_type,
            file_sha256,
            file_data,
            status,
            result,
            reconciliation_id: committed_reconciliation_id,
        } = stored;
        lock_reads_of_file(ws_id, &file_sha256).await?;
        let stored_extraction = result.map(|db::Json(extraction)| extraction);

        let mut fa_choice = override_fa_id;
        let mut start_choice = override_start;
        let mut end_choice = override_end;
        if let Some(rec_id) = committed_reconciliation_id {
            let linked: LinkedReconciliationRow = db::query!(
                "SELECT r.financial_account_id, fa.name AS account_name, fa.account_kind, r.status,
                        r.statement_start_date, r.statement_end_date
                 FROM reconciliations r
                 JOIN financial_accounts fa ON fa.id = r.financial_account_id
                 WHERE r.workspace_id = {ws_id} AND r.id = {rec_id}"
            )
            .select_one_as()
            .await?
            .ok_or_else(|| laravel::Error::msg("Reconciliation not found"))?;
            let already_imported = format!(
                "This statement was already imported into {}, {} to {}",
                linked.account_name, linked.statement_start_date, linked.statement_end_date
            );
            let is_repeat = override_fa_id.is_none_or(|id| id == linked.financial_account_id)
                && linked.covers(
                    override_start.unwrap_or(linked.statement_start_date),
                    override_end.unwrap_or(linked.statement_end_date),
                );
            if !is_repeat {
                return Ok(Err(ExtractionCommitRejection::AlreadyImported {
                    reconciliation_id: rec_id,
                    message: already_imported,
                }));
            }
            let has_document = ReconciliationService::has_statement_document(ws_id, rec_id).await?;
            let printed = match &stored_extraction {
                Some(extraction) => printed_lines(extraction, &linked.account_kind)?,
                None => Vec::new(),
            };
            let read_lines = printed.len();
            let account_id = linked.financial_account_id;
            let added =
                lines_added_by_other_reads(ws_id, account_id, extraction_id, &file_sha256, printed, Some(rec_id))
                    .await?;
            let missing_lines = missing_statement_lines(ws_id, rec_id, extraction_id, read_lines, &added).await?;
            if has_document && missing_lines == 0 {
                let matched_count: i64 = db::query!(
                    "SELECT COUNT(*)::bigint FROM reconciliation_matches
                     WHERE workspace_id = {ws_id} AND reconciliation_id = {rec_id}"
                )
                .scalar()
                .await?
                .unwrap_or(0);
                return Ok(Ok(ExtractionCommitOutcome {
                    reconciliation_id: rec_id,
                    created: false,
                    lines_added: 0,
                    auto_result: crate::accounting::AutoMatchResult {
                        matched_count: matched_count as usize,
                        skipped_count: 0,
                        matches: Vec::new(),
                    },
                    extraction: stored_extraction,
                }));
            }
            if linked.status != "in_progress" {
                let next_step = if has_document {
                    ", so no lines were added. Reopen it to add the lines that are missing."
                } else {
                    ". Reopen it to attach the statement again."
                };
                return Ok(Err(ExtractionCommitRejection::AlreadyImported {
                    reconciliation_id: rec_id,
                    message: format!("{already_imported}, which is finalized{next_step}"),
                }));
            }
            fa_choice = Some(linked.financial_account_id);
            start_choice = Some(linked.statement_start_date);
            end_choice = Some(linked.statement_end_date);
        }

        match status.as_str() {
            "processing" => return Ok(Err(ExtractionCommitRejection::Processing)),
            "rejected" => {
                let reason = stored_extraction
                    .as_ref()
                    .and_then(|extraction| extraction.reasons.first())
                    .cloned()
                    .unwrap_or_else(|| "The uploaded file is not a bank statement".to_string());
                return Ok(Err(ExtractionCommitRejection::Rejected(reason)));
            }
            "failed" => {
                let reason = stored_extraction
                    .as_ref()
                    .and_then(|extraction| extraction.reasons.first())
                    .cloned()
                    .unwrap_or_else(|| "The statement couldn't be read".to_string());
                return Ok(Err(ExtractionCommitRejection::Failed(reason)));
            }
            "completed" => {}
            other => {
                return Ok(Err(ExtractionCommitRejection::Invalid(format!(
                    "Statement extraction has unsupported status '{other}'"
                ))));
            }
        }

        let Some(extraction) = stored_extraction else {
            return Ok(Err(ExtractionCommitRejection::Invalid(
                "Statement extraction result is missing".to_string(),
            )));
        };
        let Some(file_data) = file_data else {
            return Ok(Err(ExtractionCommitRejection::Invalid(
                "The file of this statement is no longer stored. Upload it again.".to_string(),
            )));
        };

        let fa_id = fa_choice
            .or(extraction.account.financial_account_id)
            .ok_or_else(|| {
                laravel::Error::msg("Could not detect financial account from statement; select an account to continue")
            })?;
        let start_date = start_choice.or(extraction.period.start).ok_or_else(|| {
            laravel::Error::msg("Could not detect statement start date from statement; provide statement_start_date")
        })?;
        let end_date = end_choice.or(extraction.period.end).ok_or_else(|| {
            laravel::Error::msg("Could not detect statement end date from statement; provide statement_end_date")
        })?;

        lock_financial_account_scope(ws_id, fa_id).await?;
        #[derive(db::FromRow)]
        struct ChosenAccountRow {
            name: String,
            account_kind: String,
            currency_code: String,
        }
        let account: Option<ChosenAccountRow> = db::query!(
            "SELECT name, account_kind, currency_code FROM financial_accounts
             WHERE id = {fa_id} AND workspace_id = {ws_id}"
        )
        .select_one_as()
        .await?;
        let Some(ChosenAccountRow {
            name: account_name,
            account_kind,
            currency_code: account_currency,
        }) = account
        else {
            return Err(laravel::Error::msg("Financial account not found"));
        };
        if let Some(currency) = &extraction.account.currency_code
            && !currency.eq_ignore_ascii_case(&account_currency)
        {
            return Ok(Err(ExtractionCommitRejection::Invalid(format!(
                "This statement is in {currency}, but {account_name} is in {account_currency}. Choose an account in {currency}."
            ))));
        }

        let existing_rec_id = if committed_reconciliation_id.is_some() {
            committed_reconciliation_id
        } else {
            let existing =
                ReconciliationService::find_reconciliation_for_period(ws_id, fa_id, start_date, end_date).await?;
            if existing.as_ref().is_some_and(|rec| rec.status != "in_progress") {
                return Err(laravel::Error::msg(
                    "A finalized reconciliation already exists for this account and statement period",
                ));
            }
            existing.map(|rec| rec.id)
        };
        let printed = printed_lines(&extraction, &account_kind)?;
        let added =
            lines_added_by_other_reads(ws_id, fa_id, extraction_id, &file_sha256, printed, existing_rec_id).await?;
        let elsewhere = added
            .values()
            .map(|line| line.reconciliation_id)
            .find(|id| Some(*id) != existing_rec_id);
        if let Some(reconciliation_id) = elsewhere {
            let other = OtherImport::find(ws_id, reconciliation_id, &file_sha256).await?;
            return Ok(Err(ExtractionCommitRejection::AlreadyImported {
                reconciliation_id,
                message: other.message(),
            }));
        }

        let (rec_id, created) = if let Some(rec_id) = existing_rec_id {
            (rec_id, false)
        } else {
            let extracted_opening = extraction
                .balances
                .opening
                .as_deref()
                .and_then(|raw| parse_strict_decimal(raw).ok());
            let extracted_ending = extraction
                .balances
                .closing
                .as_deref()
                .and_then(|raw| parse_strict_decimal(raw).ok());
            let ending_balance = override_ending_balance.or(extracted_ending).ok_or_else(|| {
                laravel::Error::msg(
                    "Could not detect statement ending balance; provide statement_ending_balance to create a new reconciliation",
                )
            })?;
            let rec = ReconciliationService::create(
                ws_id,
                CreateReconciliationInput {
                    financial_account_id: fa_id,
                    statement_start_date: start_date,
                    statement_end_date: end_date,
                    beginning_balance: extracted_opening,
                    statement_ending_balance: ending_balance,
                },
            )
            .await?;
            (rec.id, true)
        };

        let locked_rec: Option<Uuid> = db::query!(
            "SELECT id FROM reconciliations
             WHERE id = {rec_id} AND workspace_id = {ws_id}
             FOR UPDATE"
        )
        .scalar()
        .await?;
        if locked_rec.is_none() {
            return Err(laravel::Error::msg("Reconciliation not found"));
        }

        #[derive(db::FromRow)]
        struct ExistingExternalIdRow {
            external_id: Option<String>,
        }
        let expected_external_ids: HashSet<String> = extraction
            .lines
            .iter()
            .enumerate()
            .map(|(index, _)| format!("extraction:{extraction_id}:line:{index}"))
            .collect();
        let existing_external_ids: Vec<ExistingExternalIdRow> = db::query!(
            "SELECT external_id FROM statement_lines
             WHERE workspace_id = {ws_id} AND reconciliation_id = {rec_id}"
        )
        .select_as()
        .await?;
        let has_unrelated_lines = existing_external_ids.iter().any(|row| {
            row.external_id
                .as_ref()
                .is_none_or(|external_id| !expected_external_ids.contains(external_id))
        });
        // Lines that stayed when the document was removed keep their matches, and only the others are added.
        let kept_external_ids: HashSet<String> = if committed_reconciliation_id.is_some() {
            existing_external_ids
                .into_iter()
                .filter_map(|row| row.external_id)
                .collect()
        } else {
            HashSet::new()
        };
        let missing_lines =
            missing_statement_lines(ws_id, rec_id, extraction_id, extraction.lines.len(), &added).await?;
        let is_complete = committed_reconciliation_id.is_some() && missing_lines == 0;
        if has_unrelated_lines && !is_complete {
            // Lines that were committed from staging cannot be removed.
            let has_committed_lines = OtherImport::find(ws_id, rec_id, &file_sha256).await?.has_committed_lines;
            let reason = match (has_committed_lines, missing_lines) {
                (false, _) => {
                    "This reconciliation already has statement lines; remove them before committing an extraction"
                }
                (true, 0) => "No line of this statement is missing in this reconciliation, so nothing was added.",
                (true, _) => {
                    "This reconciliation has lines that were committed from the review list and stay there, so this \
                     statement was not added to it. Add the lines that are missing with Import Statement CSV on the \
                     page of the reconciliation."
                }
            };
            return Ok(Err(ExtractionCommitRejection::Invalid(reason.to_string())));
        }

        let page_rows: Vec<StoredExtractionPageRow> = db::query!(
            "SELECT png FROM statement_extraction_pages
             WHERE workspace_id = {ws_id} AND extraction_id = {extraction_id}
             ORDER BY page_index ASC"
        )
        .select_as()
        .await?;
        let rendered_pages: Vec<(String, Vec<u8>)> = page_rows
            .into_iter()
            .filter_map(|row| row.png.map(|png| ("image/png".to_string(), png)))
            .collect();
        if rendered_pages.is_empty() {
            return Ok(Err(ExtractionCommitRejection::Invalid(
                "Statement extraction pages are missing".to_string(),
            )));
        }

        ReconciliationService::upsert_statement_document(
            ws_id,
            actor_id,
            StatementDocumentInput::new(rec_id, filename, content_type, file_data, rendered_pages)
                .preserving_extraction(extraction_id),
        )
        .await?;

        let mut line_inputs = Vec::with_capacity(extraction.lines.len());
        for (index, line) in (0..).zip(&extraction.lines) {
            let external_id = format!("extraction:{extraction_id}:line:{index}");
            if kept_external_ids.contains(&external_id) || added.contains_key(&index) {
                continue;
            }
            let amount = statement_line_amount(&account_kind, parse_strict_decimal(&line.amount)?);
            let confidence = format!("{:.3}", line.confidence)
                .parse::<Decimal>()
                .unwrap_or_else(|_| Decimal::from(0));
            line_inputs.push(ExtractedStatementLineInput {
                transaction_date: line.transaction_date,
                description: line.description.clone(),
                reference: line.reference.clone(),
                amount,
                external_id: Some(external_id),
                bbox: line.bbox,
                page: Some(line.page),
                confidence,
            });
        }
        let lines_added = line_inputs.len();
        if !line_inputs.is_empty() {
            ReconciliationService::add_extracted_statement_lines(ws_id, rec_id, extraction_id, line_inputs).await?;
        }
        if committed_reconciliation_id.is_none() {
            let actor = IngestionActor::user(actor_id, str::uuid());
            mark_lines_of_other_reads(ws_id, extraction_id, &file_sha256, actor).await?;
        }

        db::query!(
            "UPDATE statement_extractions
             SET reconciliation_id = {rec_id}, updated_at = now()
             WHERE workspace_id = {ws_id} AND id = {extraction_id}"
        )
        .update()
        .await?;

        let auto_result = if auto_match.unwrap_or(!extraction.has_failed_error_check()) {
            let candidates = load_ledger_candidates_for_reconciliation(ws_id, &ws_currency, rec_id).await?;
            ReconciliationService::auto_match(ws_id, actor_id, rec_id, None, "exact", &candidates).await?
        } else {
            crate::accounting::AutoMatchResult {
                matched_count: 0,
                skipped_count: 0,
                matches: Vec::new(),
            }
        };

        Ok(Ok(ExtractionCommitOutcome {
            reconciliation_id: rec_id,
            created,
            lines_added,
            auto_result,
            extraction: Some(extraction),
        }))
    })
    .await;

    let commit_res = map_domain_err(commit_res)?;
    let outcome = match commit_res {
        Ok(outcome) => outcome,
        Err(ExtractionCommitRejection::NotFound) => laravel::abort!(404, "Statement extraction not found"),
        Err(ExtractionCommitRejection::Processing) => {
            laravel::abort!(409, "Statement is still being read")
        }
        Err(ExtractionCommitRejection::Rejected(reason) | ExtractionCommitRejection::Failed(reason)) => {
            laravel::abort!(422, "{reason}")
        }
        Err(ExtractionCommitRejection::Invalid(reason)) => laravel::abort!(422, "{reason}"),
        Err(ExtractionCommitRejection::AlreadyImported {
            reconciliation_id,
            message,
        }) => {
            return Ok((
                StatusCode::CONFLICT,
                Json(json!({
                    "message": message,
                    "reconciliation_id": reconciliation_id,
                    "redirect_url": format!("/w/{ws_slug}/reconciliations/{reconciliation_id}"),
                })),
            )
                .into_response());
        }
    };

    let rec_id = outcome.reconciliation_id;
    let redirect_url = format!("/w/{ws_slug}/reconciliations/{rec_id}");
    if is_inertia {
        return Ok(laravel::http::Redirect::to(&redirect_url)
            .with_status(StatusCode::SEE_OTHER)
            .into_response());
    }

    Ok(Json(json!({
        "reconciliation_id": rec_id,
        "created": outcome.created,
        "lines_added": outcome.lines_added,
        "redirect_url": redirect_url,
        "matched_count": outcome.auto_result.matched_count,
        "skipped_count": outcome.auto_result.skipped_count,
        "matches": outcome.auto_result.matches,
        "extraction_id": extraction_id,
        "extraction": outcome.extraction,
    }))
    .into_response())
}

pub async fn smart_upload(auth: Auth<User>, input: ValidRequest<SmartUploadForm>) -> laravel::Result<Response> {
    let Some(user) = auth.user().await? else {
        laravel::abort!(401, "Authentication required");
    };
    let (data, request) = input.into_parts();
    let current = current_workspace(&request)?;
    user.authorize(WorkspacePolicy::reconcile, &current.workspace).await?;

    let is_inertia = request.headers().contains_key("x-inertia");
    let commit = data.commit.unwrap_or(false);
    let force_re_read = data.force_re_read.unwrap_or(false);

    let extraction_id = match data
        .extraction_id
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        Some(raw) => match Uuid::parse_str(raw) {
            Ok(id) => Some(id),
            Err(_) => laravel::abort!(422, "Invalid extraction_id '{raw}'"),
        },
        None => None,
    };
    if let Some(extraction_id) = extraction_id {
        if data.file.is_some() || data.data_base64.is_some() {
            laravel::abort!(422, "Provide either extraction_id or a statement file, not both");
        }
        if !commit {
            laravel::abort!(422, "extraction_id is only valid when commit is true");
        }
        return commit_extraction_upload(ExtractionCommitInput {
            ws_id: current.workspace.id,
            ws_slug: current.workspace.slug.clone(),
            ws_currency: current.workspace.functional_currency.clone(),
            actor_id: user.id as i64,
            role: current.role,
            extraction_id,
            override_fa_raw: data.financial_account_id,
            override_start_raw: data.statement_start_date,
            override_end_raw: data.statement_end_date,
            override_ending_raw: data.statement_ending_balance,
            auto_match: data.auto_match,
            is_inertia,
        })
        .await;
    }

    let (raw_filename, declared_mime, bytes): (String, Option<String>, Vec<u8>) = if let Some(file) = data.file {
        if file.size() as usize > MAX_STATEMENT_UPLOAD_BYTES {
            laravel::abort!(413, "Statement file exceeds maximum allowed size of 15 MB");
        }
        let fname = if file.client_name().trim().is_empty() {
            "statement".to_string()
        } else {
            file.client_name().to_string()
        };
        let mime = file
            .content_type()
            .or_else(|| file.client_content_type())
            .map(ToString::to_string);
        let bytes = file
            .bytes()
            .await
            .map_err(|e| laravel::Error::msg(format!("Failed to read uploaded file: {e}")))?;
        (fname, mime, bytes)
    } else if let Some(b64) = data.data_base64 {
        let trimmed = b64.trim();
        let payload = trimmed.split_once(";base64,").map_or(trimmed, |(_, rest)| rest);
        let non_ws_len = payload.bytes().filter(|b| !b.is_ascii_whitespace()).count();
        if non_ws_len > MAX_STATEMENT_BASE64_BYTES {
            laravel::abort!(
                413,
                "Statement file exceeds the maximum allowed size of {} MB",
                MAX_STATEMENT_UPLOAD_BYTES / (1024 * 1024)
            );
        }
        let bytes = decode_base64(payload)?;
        let fname = data
            .filename
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "statement".to_string());
        (fname, data.content_type, bytes)
    } else {
        laravel::abort!(422, "Provide a statement file (multipart 'file' or JSON 'data_base64')");
    };

    if bytes.is_empty() {
        laravel::abort!(422, "Uploaded statement file is empty");
    }
    if bytes.len() > MAX_STATEMENT_UPLOAD_BYTES {
        laravel::abort!(
            413,
            "Statement file exceeds the maximum allowed size of {} MB",
            MAX_STATEMENT_UPLOAD_BYTES / (1024 * 1024)
        );
    }

    let safe_filename = sanitize_header_filename(&raw_filename);
    let content_type = detect_allowed_statement_mime(&bytes, declared_mime.as_deref())?;

    let ws_id = current.workspace.id;
    let ws_slug = current.workspace.slug.clone();
    let ws_currency = current.workspace.functional_currency.clone();
    let actor_id = user.id as i64;
    let role = current.role;

    let override_fa_id: Option<Uuid> = match data
        .financial_account_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(raw) => match Uuid::parse_str(raw) {
            Ok(id) => Some(id),
            Err(_) => laravel::abort!(422, "Invalid financial_account_id '{raw}'"),
        },
        None => None,
    };
    let override_start: Option<Date> = match data
        .statement_start_date
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(raw) => Some(parse_date(raw, "statement_start_date")?),
        None => None,
    };
    let override_end: Option<Date> = match data
        .statement_end_date
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(raw) => Some(parse_date(raw, "statement_end_date")?),
        None => None,
    };
    let override_ending_balance: Option<Decimal> = match data
        .statement_ending_balance
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(raw) => Some(map_domain_err(parse_strict_decimal(raw))?),
        None => None,
    };

    if !commit {
        let reading_unavailable = if matches!(content_type, "application/pdf" | "image/png" | "image/jpeg") {
            crate::ai::Ai::for_workspace(ws_id, None)
                .ready(crate::statement_reading::STATEMENT_EXTRACTION)
                .await?
                .err()
        } else {
            None
        };
        let pdf_vision_available = content_type == "application/pdf" && reading_unavailable.is_none();
        let prepared_pdf = if pdf_vision_available {
            Some(map_domain_err(prepare_pdf(&bytes).await)?)
        } else {
            None
        };
        let pdf_text = if let Some(prepared) = prepared_pdf.as_ref() {
            Some(prepared.text.plain_text())
        } else if content_type == "application/pdf" {
            // An unavailable enhancement must not fall back to misleading raw PDF syntax.
            match map_domain_err(read_text_layer_for_manual_metadata(&bytes).await)? {
                Some(text) => Some(text.plain_text()),
                None => Some(String::new()),
            }
        } else {
            None
        };
        let detection_bytes = bytes.clone();
        let detection_filename = safe_filename.clone();
        let probe_res = with_workspace_context(ws_id, Some(actor_id), role, async move |_ctx| {
            assert_operational_write_allowed(ws_id).await?;
            let accounts = FinancialAccountService::list(ws_id).await?;
            let detection = detect_statement_metadata(
                &detection_filename,
                content_type,
                &detection_bytes,
                pdf_text.as_deref(),
                &accounts,
            );
            if !detection.is_statement {
                return Err(laravel::Error::msg(detection.rejection_reason.unwrap_or_else(|| {
                    "Uploaded file does not appear to be a bank statement".to_string()
                })));
            }
            let existing = if let (Some(fa_id), Some(s_str), Some(e_str)) = (
                detection.detected_financial_account_id,
                detection.statement_start_date.as_deref(),
                detection.statement_end_date.as_deref(),
            ) && let (Ok(sd), Ok(ed)) = (s_str.parse::<Date>(), e_str.parse::<Date>())
            {
                ReconciliationService::find_reconciliation_for_period(ws_id, fa_id, sd, ed).await?
            } else {
                None
            };
            Ok((detection, existing))
        })
        .await;

        let (detection, existing) = map_domain_err(probe_res)?;
        let mut extraction_id = None;
        let mut extraction_reused = false;
        let mut extraction = Value::Null;
        let prepared_pages = match content_type {
            "image/png" | "image/jpeg" => {
                map_domain_err(StatementReading::prepare_image(ws_id, bytes.clone()).await)?.map(|page| vec![page])
            }
            "application/pdf" => prepared_pdf.map(|prepared| prepared.pages),
            _ => None,
        };
        if let Some(pages) = prepared_pages {
            let start = StatementReading::start_with_file_outcome(
                ws_id,
                actor_id,
                &safe_filename,
                content_type,
                pages,
                Some(bytes.clone()),
                force_re_read,
            )
            .await?;
            if let Some(start) = start {
                extraction_reused = start.reused;
                extraction_id = Some(start.extraction_id);
                if let Some((_, stored)) = StatementReading::find(ws_id, start.extraction_id).await? {
                    extraction = json!(stored);
                }
            }
        }
        return Ok(Json(json!({
            "extraction_id": extraction_id,
            "extraction": extraction,
            "extraction_reused": extraction_reused,
            "extraction_error": reading_unavailable.map(|error| error.class()),
            "detected_financial_account_id": detection.detected_financial_account_id,
            "detected_financial_account_name": detection.detected_financial_account_name,
            "detected_year": detection.detected_year,
            "detected_month": detection.detected_month,
            "statement_start_date": detection.statement_start_date,
            "statement_end_date": detection.statement_end_date,
            "statement_ending_balance": detection.statement_ending_balance,
            "existing_reconciliation_id": existing.as_ref().map(|r| r.id),
            "existing_reconciliation_status": existing.as_ref().map(|r| r.status.clone()),
            "confidence": detection.confidence,
            "reasons": detection.reasons,
        }))
        .into_response());
    }

    let pdf_text = if content_type == "application/pdf" {
        match map_domain_err(read_text_layer_for_manual_metadata(&bytes).await)? {
            Some(text) => Some(text.plain_text()),
            None => Some(String::new()),
        }
    } else {
        None
    };
    let commit_res = with_workspace_context(ws_id, Some(actor_id), role, async move |_ctx| {
        let accounts = FinancialAccountService::list(ws_id).await?;
        let detection = detect_statement_metadata(&safe_filename, content_type, &bytes, pdf_text.as_deref(), &accounts);
        if !detection.is_statement {
            return Err(laravel::Error::msg(
                detection
                    .rejection_reason
                    .unwrap_or_else(|| "Uploaded file does not appear to be a bank statement".to_string()),
            ));
        }

        let fa_id = override_fa_id
            .or(detection.detected_financial_account_id)
            .ok_or_else(|| {
                laravel::Error::msg("Could not detect financial account from statement; select an account to continue")
            })?;
        let start_date = override_start
            .or_else(|| {
                detection
                    .statement_start_date
                    .as_deref()
                    .and_then(|s| s.parse::<Date>().ok())
            })
            .ok_or_else(|| {
                laravel::Error::msg(
                    "Could not detect statement start date from statement; provide statement_start_date",
                )
            })?;
        let end_date = override_end
            .or_else(|| {
                detection
                    .statement_end_date
                    .as_deref()
                    .and_then(|s| s.parse::<Date>().ok())
            })
            .ok_or_else(|| {
                laravel::Error::msg("Could not detect statement end date from statement; provide statement_end_date")
            })?;

        lock_financial_account_scope(ws_id, fa_id).await?;
        let locked_fa: Option<Uuid> = db::query!(
            "SELECT id FROM financial_accounts
             WHERE id = {fa_id} AND workspace_id = {ws_id}"
        )
        .scalar()
        .await?;
        if locked_fa.is_none() {
            return Err(laravel::Error::msg("Financial account not found"));
        }

        let existing =
            ReconciliationService::find_reconciliation_for_period(ws_id, fa_id, start_date, end_date).await?;
        let (rec_id, created) = if let Some(rec) = existing {
            if rec.status != "in_progress" {
                return Err(laravel::Error::msg(
                    "A finalized reconciliation already exists for this account and statement period",
                ));
            }
            (rec.id, false)
        } else {
            let detected_ending = detection
                .statement_ending_balance
                .as_deref()
                .and_then(|s| parse_strict_decimal(s).ok());
            let ending_balance = override_ending_balance.or(detected_ending).ok_or_else(|| {
                laravel::Error::msg(
                    "Could not detect statement ending balance; provide statement_ending_balance to create a new reconciliation",
                )
            })?;
            let rec = ReconciliationService::create(
                ws_id,
                CreateReconciliationInput {
                    financial_account_id: fa_id,
                    statement_start_date: start_date,
                    statement_end_date: end_date,
                    beginning_balance: None,
                    statement_ending_balance: ending_balance,
                },
            )
            .await?;
            (rec.id, true)
        };

        let rendered_pages: Vec<(String, Vec<u8>)> = if content_type.starts_with("image/") {
            vec![(content_type.to_string(), bytes.clone())]
        } else {
            Vec::new()
        };

        ReconciliationService::upsert_statement_document(
            ws_id,
            actor_id,
            StatementDocumentInput::new(rec_id, safe_filename, content_type.to_string(), bytes, rendered_pages),
        )
        .await?;

        let auto_result = if data.auto_match.unwrap_or(true) {
            let candidates = load_ledger_candidates_for_reconciliation(ws_id, &ws_currency, rec_id).await?;
            ReconciliationService::auto_match(ws_id, actor_id, rec_id, None, "exact", &candidates).await?
        } else {
            crate::accounting::AutoMatchResult {
                matched_count: 0,
                skipped_count: 0,
                matches: Vec::new(),
            }
        };

        Ok((rec_id, created, auto_result))
    })
    .await;

    let (rec_id, created, auto_result) = map_domain_err(commit_res)?;
    let redirect_url = format!("/w/{ws_slug}/reconciliations/{rec_id}");
    if is_inertia {
        return Ok(laravel::http::Redirect::to(&redirect_url)
            .with_status(StatusCode::SEE_OTHER)
            .into_response());
    }

    Ok(Json(json!({
        "reconciliation_id": rec_id,
        "created": created,
        "redirect_url": redirect_url,
        "matched_count": auto_result.matched_count,
        "skipped_count": auto_result.skipped_count,
        "matches": auto_result.matches,
    }))
    .into_response())
}
