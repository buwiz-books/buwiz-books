use std::collections::{BTreeSet, HashMap, HashSet};

use laravel::db;
use laravel::numeric::Decimal;
use laravel::str::{self, Uuid};
use laravel::time::civil::Date;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::accounting::journal::JournalWithLines;
use crate::accounting::money::normalize_currency;
use crate::accounting::period_close::PeriodCloseService;
use crate::accounting::reconciliation_smart::normalize_text;
use crate::accounting::statement_pictures::{StatementEnd, delete_statement_pictures, lock_statement_reads};
use crate::batch_item;
use crate::events::{ReconciliationFinalized, ReconciliationUpdated, now_iso8601};
use crate::lock_order::lock_financial_account_scope;
use crate::migration::write_authority::{MigrationProductionWriteAuthority, assert_operational_write_allowed};
use crate::models::{FinancialAccount, JournalLine, Reconciliation, ReconciliationMatch, StatementLine};

/// Who paired a statement line with its entry.
#[derive(Debug, Clone, Copy)]
enum MatchSource {
    Person,
    Automatic,
}

impl MatchSource {
    fn as_str(self) -> &'static str {
        match self {
            Self::Person => "person",
            Self::Automatic => "automatic",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateFinancialAccountInput {
    pub account_id: Uuid,
    pub name: String,
    pub institution_name: Option<String>,
    pub account_mask: Option<String>,
    pub account_kind: String,
    pub currency_code: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateFinancialAccountInput {
    pub account_id: Option<Uuid>,
    pub name: String,
    pub institution_name: Option<String>,
    pub account_mask: Option<String>,
    pub currency_code: Option<String>,
    pub is_active: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateReconciliationInput {
    pub financial_account_id: Uuid,
    pub statement_start_date: Date,
    pub statement_end_date: Date,
    pub beginning_balance: Option<Decimal>,
    pub statement_ending_balance: Decimal,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StatementLineInput {
    pub transaction_date: Date,
    pub description: String,
    pub reference: Option<String>,
    pub amount: Decimal,
    pub external_id: Option<String>,
    #[serde(default)]
    pub bbox: Option<[i32; 4]>,
    #[serde(default)]
    pub page: Option<i32>,
}

#[derive(Debug, Default, Serialize)]
pub struct ImportedStatementLines {
    pub statement_lines: Vec<StatementLine>,
    pub errors: Vec<StatementLineError>,
}

#[derive(Debug, Serialize)]
pub struct StatementLineError {
    /// The position in the request, because a line that was left out has no ID.
    pub index: usize,
    pub message: String,
}

#[derive(Debug, Clone)]
pub struct ExtractedStatementLineInput {
    pub transaction_date: Date,
    pub description: String,
    pub reference: Option<String>,
    pub amount: Decimal,
    pub external_id: Option<String>,
    pub bbox: Option<[i32; 4]>,
    pub page: Option<i32>,
    pub confidence: Decimal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExtractedStatementLineDisposition {
    Inserted,
    Existing,
}

#[derive(Debug, Clone)]
pub struct ExtractedStatementLineOutcome {
    pub line: StatementLine,
    pub disposition: ExtractedStatementLineDisposition,
}

#[derive(Debug, Clone)]
pub struct StatementDocumentInput {
    pub reconciliation_id: Uuid,
    pub filename: String,
    pub content_type: String,
    pub file_data: Vec<u8>,
    pub rendered_pages: Vec<(String, Vec<u8>)>,
    pub preserved_extraction_id: Option<Uuid>,
}

impl StatementDocumentInput {
    pub fn new(
        reconciliation_id: Uuid,
        filename: String,
        content_type: String,
        file_data: Vec<u8>,
        rendered_pages: Vec<(String, Vec<u8>)>,
    ) -> Self {
        Self {
            reconciliation_id,
            filename,
            content_type,
            file_data,
            rendered_pages,
            preserved_extraction_id: None,
        }
    }

    pub fn preserving_extraction(mut self, extraction_id: Uuid) -> Self {
        self.preserved_extraction_id = Some(extraction_id);
        self
    }
}

#[derive(Debug, Clone, db::FromRow)]
pub struct StatementPageImage {
    pub page_index: i32,
    pub content_type: String,
    pub image_data: Vec<u8>,
}

#[derive(Debug, Clone, db::FromRow)]
pub struct ProofPage {
    pub id: Uuid,
    pub page_index: i32,
}

#[derive(Debug, Clone)]
pub struct StatementPageVersion {
    pub page_index: i32,
    pub version: String,
}

#[derive(Debug, Clone)]
pub struct StatementDocumentRecord {
    pub id: Uuid,
    pub filename: String,
    pub content_type: String,
    pub file_size_bytes: i64,
    pub file_data: Vec<u8>,
}

#[derive(Debug, Clone, Serialize)]
pub struct StatementDocumentMeta {
    pub id: Uuid,
    pub filename: String,
    pub content_type: String,
    pub file_size_bytes: i64,
    pub page_count: usize,
}

#[derive(Debug, Clone)]
pub struct ReconfigureReconciliationInput {
    pub statement_start_date: Option<Date>,
    pub statement_end_date: Option<Date>,
    pub beginning_balance: Option<Option<Decimal>>,
    pub statement_ending_balance: Option<Decimal>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ReconciliationCommentView {
    pub id: Uuid,
    pub reconciliation_id: Uuid,
    pub user_id: i64,
    pub user_name: String,
    pub user_email: String,
    pub body: String,
    pub statement_line_id: Option<Uuid>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct ReconciliationIndexStats {
    pub statement_line_count: usize,
    pub matched_line_count: usize,
    pub unmatched_line_count: usize,
    pub has_statement_document: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct AutoMatchResult {
    pub matched_count: usize,
    pub skipped_count: usize,
    pub matches: Vec<ReconciliationMatch>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ReconciliationDetail {
    pub reconciliation: Reconciliation,
    pub statement_lines: Vec<StatementLine>,
    pub matches: Vec<ReconciliationMatch>,
    pub cleared_balance: Decimal,
    pub uncleared_total: Decimal,
    pub difference: Decimal,
}

#[derive(db::FromRow)]
struct LinkedAccountInfo {
    account_number: String,
    name: String,
    account_type: String,
    normal_balance: String,
    is_active: bool,
}

#[derive(db::FromRow)]
struct MatchToMove {
    id: Uuid,
    reconciliation_id: Uuid,
    statement_line_id: Uuid,
    journal_line_id: Uuid,
    statement_end_date: Date,
    in_foreign_currency: bool,
    account_id: Uuid,
    currency_code: String,
    debit: Decimal,
    credit: Decimal,
    foreign_debit: Decimal,
    foreign_credit: Decimal,
}

impl MatchToMove {
    fn fits(&self, line: &JournalLine) -> bool {
        let same_amount = if self.in_foreign_currency {
            line.currency_code == self.currency_code
                && line.foreign_debit == self.foreign_debit
                && line.foreign_credit == self.foreign_credit
        } else {
            line.debit == self.debit && line.credit == self.credit
        };
        line.account_id == self.account_id && same_amount
    }
}

#[derive(db::FromRow)]
struct CandidateJournalLine {
    id: Uuid,
    account_id: Uuid,
    currency_code: String,
    debit: Decimal,
    credit: Decimal,
    foreign_debit: Decimal,
    foreign_credit: Decimal,
    entry_date: Date,
    status: String,
}

/// A line of an entry that is taken back, takes another one back or replaces one.
#[derive(db::FromRow)]
struct CorrectedLine {
    id: Uuid,
    journal_id: Uuid,
    /// The entry before it in the correction: the one that it takes back, or the take-back of the one that it replaces.
    follows: Option<Uuid>,
    entry_date: Date,
    /// The currency and the signed amount that the bank account counts in.
    currency_code: String,
    amount: Decimal,
    is_matched: bool,
}

impl CorrectedLine {
    fn stands_in_for(&self, old: &Self) -> bool {
        self.entry_date == old.entry_date && self.currency_code == old.currency_code && self.amount == old.amount
    }

    fn cancels(&self, other: &Self) -> bool {
        self.currency_code == other.currency_code && self.amount == -other.amount.clone()
    }

    fn cancels_on_the_same_day(&self, other: &Self) -> bool {
        self.entry_date == other.entry_date && self.cancels(other)
    }
}

/// Takes the first line that fits out of `lines`.
fn take_line<'a>(
    lines: &mut Vec<&'a CorrectedLine>,
    fits: impl Fn(&CorrectedLine) -> bool,
) -> Option<&'a CorrectedLine> {
    let position = lines.iter().position(|line| fits(line))?;
    Some(lines.remove(position))
}

#[derive(db::FromRow)]
struct ClearedLineRow {
    account_id: Uuid,
    debit: Decimal,
    credit: Decimal,
    foreign_debit: Decimal,
    foreign_credit: Decimal,
    status: String,
}

fn expected_account_type_for_kind(account_kind: &str) -> laravel::Result<&'static str> {
    match account_kind {
        "bank" | "cash" | "ewallet" | "other" => Ok("asset"),
        "credit_card" => Ok("liability"),
        other => Err(laravel::Error::msg(format!(
            "Invalid financial account_kind '{other}'; expected bank, cash, credit_card, ewallet, or other"
        ))),
    }
}

/// The amount of a statement line for an amount that is printed with a minus for money out. A card's account holds what
/// is owed, so a charge adds to it.
pub(crate) fn statement_line_amount(account_kind: &str, printed: Decimal) -> Decimal {
    if account_kind == "credit_card" {
        -printed
    } else {
        printed
    }
}

fn signed_impact(normal_balance: &str, debit: Decimal, credit: Decimal) -> Decimal {
    if normal_balance == "credit" {
        credit - debit
    } else {
        debit - credit
    }
}

/// Bank statements carry amounts at the minor units of the currency, while the ledger keeps eight
/// decimals for a converted amount. The minor units are those of `resources/js/lib/money.ts`.
pub(crate) fn round_to_minor_units(amount: &Decimal, currency_code: &str) -> Decimal {
    amount.round(match currency_code {
        "JPY" => 0,
        "BHD" | "IQD" | "JOD" | "KWD" | "LYD" | "OMR" | "TND" => 3,
        _ => 2,
    })
}

pub struct FinancialAccountService;

impl FinancialAccountService {
    pub async fn list(workspace_id: Uuid) -> laravel::Result<Vec<FinancialAccount>> {
        db::query!(
            "SELECT id, workspace_id, account_id, name, institution_name, account_mask,
                    account_kind, currency_code, is_active, created_at, updated_at
             FROM financial_accounts
             WHERE workspace_id = {workspace_id}
             ORDER BY name ASC"
        )
        .select_as()
        .await
    }

    pub async fn create(workspace_id: Uuid, input: CreateFinancialAccountInput) -> laravel::Result<FinancialAccount> {
        assert_operational_write_allowed(workspace_id).await?;
        Self::create_unchecked(workspace_id, input).await
    }

    pub(crate) async fn create_with_migration_authority(
        workspace_id: Uuid,
        input: CreateFinancialAccountInput,
        _authority: &MigrationProductionWriteAuthority,
    ) -> laravel::Result<FinancialAccount> {
        Self::create_unchecked(workspace_id, input).await
    }

    async fn create_unchecked(
        workspace_id: Uuid,
        input: CreateFinancialAccountInput,
    ) -> laravel::Result<FinancialAccount> {
        let name = input.name.trim().to_string();
        if name.is_empty() {
            return Err(laravel::Error::msg("Financial account name cannot be empty"));
        }
        let expected_type = expected_account_type_for_kind(&input.account_kind)?;
        // Before the ledger account, because a change of the functional currency locks them in this order too.
        let functional_currency: String =
            db::query!("SELECT functional_currency FROM workspaces WHERE id = {workspace_id} FOR SHARE")
                .scalar()
                .await?
                .ok_or_else(|| laravel::Error::msg("Workspace not found"))?;
        Self::validate_linked_account(workspace_id, input.account_id, expected_type).await?;
        let currency = normalize_currency(input.currency_code.as_deref().unwrap_or(&functional_currency))?;

        let id = str::uuid();
        let account_id = input.account_id;
        let institution_name = input.institution_name;
        let account_mask = input.account_mask;
        let account_kind = input.account_kind;

        db::query!(
            "INSERT INTO financial_accounts (
                 id, workspace_id, account_id, name, institution_name, account_mask,
                 account_kind, currency_code, is_active
             )
             VALUES (
                 {id}, {workspace_id}, {account_id}, {name}, {institution_name}, {account_mask},
                 {account_kind}, {currency}, TRUE
             )
             RETURNING id, workspace_id, account_id, name, institution_name, account_mask,
                       account_kind, currency_code, is_active, created_at, updated_at"
        )
        .insert_returning_as()
        .await?
        .ok_or_else(|| laravel::Error::msg("Failed to create financial account"))
    }

    pub async fn update(
        workspace_id: Uuid,
        financial_account_id: Uuid,
        input: UpdateFinancialAccountInput,
    ) -> laravel::Result<FinancialAccount> {
        assert_operational_write_allowed(workspace_id).await?;
        lock_financial_account_scope(workspace_id, financial_account_id).await?;
        let existing: Option<FinancialAccount> = db::query!(
            "SELECT id, workspace_id, account_id, name, institution_name, account_mask,
                    account_kind, currency_code, is_active, created_at, updated_at
             FROM financial_accounts
             WHERE id = {financial_account_id} AND workspace_id = {workspace_id}
             FOR UPDATE"
        )
        .select_one_as()
        .await?;

        let Some(existing) = existing else {
            return Err(laravel::Error::msg("Financial account not found"));
        };

        let name = input.name.trim().to_string();
        if name.is_empty() {
            return Err(laravel::Error::msg("Financial account name cannot be empty"));
        }

        let next_account_id = input.account_id.unwrap_or(existing.account_id);
        let next_active = input.is_active.unwrap_or(existing.is_active);
        let next_currency = match input.currency_code.as_deref() {
            Some(code) => normalize_currency(code)?,
            None => existing.currency_code.clone(),
        };
        let repointing = next_account_id != existing.account_id;
        let changing_currency = next_currency != existing.currency_code;
        let activating = !existing.is_active && next_active;
        let deactivating = existing.is_active && !next_active;

        if repointing || changing_currency {
            let has_any_reconciliation: bool = db::query!(
                "SELECT EXISTS (
                    SELECT 1 FROM reconciliations
                    WHERE workspace_id = {workspace_id}
                      AND financial_account_id = {financial_account_id}
                      AND status <> 'cancelled'
                )"
            )
            .scalar()
            .await?
            .unwrap_or(false);

            if has_any_reconciliation {
                return Err(laravel::Error::msg(if repointing {
                    "Cannot repoint financial account while reconciliations reference it"
                } else {
                    "Cannot change the currency of a financial account while reconciliations reference it"
                }));
            }
        }

        if changing_currency {
            let imported_currency: Option<String> = db::query!(
                "SELECT item.currency_code
                 FROM ingestion_items item
                 JOIN ingestion_envelopes envelope
                   ON envelope.workspace_id = item.workspace_id AND envelope.id = item.envelope_id
                 WHERE envelope.workspace_id = {workspace_id}
                   AND envelope.financial_account_id = {financial_account_id}
                   AND item.currency_code <> {next_currency}
                   AND item.ingestion_state NOT IN ('superseded', 'removed')
                 LIMIT 1"
            )
            .scalar()
            .await?;
            if let Some(currency) = imported_currency {
                return Err(laravel::Error::msg(format!(
                    "Cannot change the currency while imported lines in {currency} are linked to this account"
                )));
            }
        }

        if deactivating {
            let has_finalized: bool = db::query!(
                "SELECT EXISTS (
                    SELECT 1 FROM reconciliations
                    WHERE workspace_id = {workspace_id}
                      AND financial_account_id = {financial_account_id}
                      AND status = 'completed'
                )"
            )
            .scalar()
            .await?
            .unwrap_or(false);

            if has_finalized {
                return Err(laravel::Error::msg(
                    "Cannot deactivate financial account while finalized reconciliations reference it",
                ));
            }
        }

        if repointing || activating {
            let expected_type = expected_account_type_for_kind(&existing.account_kind)?;
            Self::validate_linked_account(workspace_id, next_account_id, expected_type).await?;
        }

        let institution_name = input.institution_name;
        let account_mask = input.account_mask;

        db::query!(
            "UPDATE financial_accounts
             SET account_id = {next_account_id},
                 name = {name},
                 institution_name = {institution_name},
                 account_mask = {account_mask},
                 currency_code = {next_currency},
                 is_active = {next_active},
                 updated_at = now()
             WHERE id = {financial_account_id} AND workspace_id = {workspace_id}
             RETURNING id, workspace_id, account_id, name, institution_name, account_mask,
                       account_kind, currency_code, is_active, created_at, updated_at"
        )
        .update_returning_as()
        .await?
        .ok_or_else(|| laravel::Error::msg("Financial account not found"))
    }

    /// The row lock holds back a deactivation of the ledger account until the financial account is saved.
    async fn validate_linked_account(
        workspace_id: Uuid,
        account_id: Uuid,
        expected_type: &str,
    ) -> laravel::Result<LinkedAccountInfo> {
        let info: Option<LinkedAccountInfo> = db::query!(
            "SELECT account_number, name, account_type, normal_balance, is_active
             FROM accounts
             WHERE id = {account_id} AND workspace_id = {workspace_id}
             FOR SHARE"
        )
        .select_one_as()
        .await?;

        let Some(info) = info else {
            return Err(laravel::Error::msg("Linked ledger account not found in workspace"));
        };
        if !info.is_active {
            return Err(laravel::Error::msg(format!(
                "The ledger account '{} {}' is not active. Activate it first, or choose another one.",
                info.account_number, info.name
            )));
        }
        if info.account_type != expected_type {
            return Err(laravel::Error::msg(format!(
                "Financial account must link to an active '{expected_type}' account, got '{}'",
                info.account_type
            )));
        }
        Ok(info)
    }
}

pub struct ReconciliationService;

impl ReconciliationService {
    pub async fn list(workspace_id: Uuid, financial_account_id: Option<Uuid>) -> laravel::Result<Vec<Reconciliation>> {
        if let Some(fa_id) = financial_account_id {
            db::query!(
                "SELECT id, workspace_id, financial_account_id, statement_start_date, statement_end_date,
                        beginning_balance, statement_ending_balance, cleared_balance, uncleared_total,
                        status, completed_at, completed_by, reopened_at, reopened_by, cancelled_at, cancelled_by,
                        created_at, updated_at
                 FROM reconciliations
                 WHERE workspace_id = {workspace_id} AND financial_account_id = {fa_id}
                 ORDER BY statement_end_date DESC, created_at DESC"
            )
            .select_as()
            .await
        } else {
            db::query!(
                "SELECT id, workspace_id, financial_account_id, statement_start_date, statement_end_date,
                        beginning_balance, statement_ending_balance, cleared_balance, uncleared_total,
                        status, completed_at, completed_by, reopened_at, reopened_by, cancelled_at, cancelled_by,
                        created_at, updated_at
                 FROM reconciliations
                 WHERE workspace_id = {workspace_id}
                 ORDER BY statement_end_date DESC, created_at DESC"
            )
            .select_as()
            .await
        }
    }

    pub async fn get_detail(workspace_id: Uuid, reconciliation_id: Uuid) -> laravel::Result<ReconciliationDetail> {
        let rec = Self::fetch_reconciliation(workspace_id, reconciliation_id).await?;
        let statement_lines: Vec<StatementLine> = db::query!(
            "SELECT id, workspace_id, reconciliation_id, transaction_date, description, reference,
                    amount, external_id, is_ignored, bbox, page, created_at, updated_at
             FROM statement_lines
             WHERE workspace_id = {workspace_id} AND reconciliation_id = {reconciliation_id}
             ORDER BY transaction_date ASC, created_at ASC"
        )
        .select_as()
        .await?;

        let matches: Vec<ReconciliationMatch> = db::query!(
            "SELECT id, workspace_id, reconciliation_id, statement_line_id, journal_line_id,
                    matched_amount, matched_by, match_source, created_at
             FROM reconciliation_matches
             WHERE workspace_id = {workspace_id} AND reconciliation_id = {reconciliation_id}
             ORDER BY created_at ASC"
        )
        .select_as()
        .await?;

        let fa = Self::fetch_financial_account(workspace_id, rec.financial_account_id).await?;
        let (cleared_balance, uncleared_total) = if rec.status == "completed" {
            (
                rec.cleared_balance
                    .clone()
                    .unwrap_or_else(|| rec.beginning_balance.clone()),
                rec.uncleared_total.clone().unwrap_or_else(|| Decimal::from(0)),
            )
        } else {
            let acct = Self::fetch_linked_account_info(workspace_id, fa.account_id).await?;
            let ws_currency = Self::fetch_workspace_functional_currency(workspace_id).await?;
            let use_foreign = fa.currency_code != ws_currency;
            let cleared_delta = Self::compute_cleared_delta(
                workspace_id,
                reconciliation_id,
                &fa,
                &acct.normal_balance,
                use_foreign,
                false,
            )
            .await?;
            let uncleared = Self::compute_uncleared_total(
                workspace_id,
                &fa,
                rec.statement_end_date,
                &acct.normal_balance,
                use_foreign.then_some(fa.currency_code.as_str()),
            )
            .await?;
            (rec.beginning_balance.clone() + cleared_delta, uncleared)
        };

        let difference = round_to_minor_units(&rec.statement_ending_balance, &fa.currency_code)
            - round_to_minor_units(&cleared_balance, &fa.currency_code);
        Ok(ReconciliationDetail {
            reconciliation: rec,
            statement_lines,
            matches,
            cleared_balance,
            uncleared_total,
            difference,
        })
    }

    pub async fn create(workspace_id: Uuid, input: CreateReconciliationInput) -> laravel::Result<Reconciliation> {
        assert_operational_write_allowed(workspace_id).await?;
        if input.statement_end_date < input.statement_start_date {
            return Err(laravel::Error::msg(
                "statement_end_date must be on or after statement_start_date",
            ));
        }

        // New reconciliations have no existing row to lock. Cooperative writers serialize
        // creation for this account on the canonical financial-account scope token instead.
        lock_financial_account_scope(workspace_id, input.financial_account_id).await?;
        let fa = Self::fetch_financial_account(workspace_id, input.financial_account_id).await?;
        if !fa.is_active {
            return Err(laravel::Error::msg(
                "Cannot start a reconciliation on an inactive financial account",
            ));
        }

        PeriodCloseService::assert_date_open(workspace_id, input.statement_end_date).await?;

        let beginning_balance = match input.beginning_balance {
            Some(bal) => bal,
            None => {
                let (fa_id, start) = (input.financial_account_id, input.statement_start_date);
                Self::previous_closing_balance(workspace_id, fa_id, start, None)
                    .await?
                    .unwrap_or(Decimal::from(0))
            }
        };

        let id = str::uuid();
        let fa_id = input.financial_account_id;
        let start = input.statement_start_date;
        let end = input.statement_end_date;
        let ending_balance = input.statement_ending_balance;

        let rec: Reconciliation = db::query!(
            "INSERT INTO reconciliations (
                 id, workspace_id, financial_account_id, statement_start_date, statement_end_date,
                 beginning_balance, statement_ending_balance, status
             )
             VALUES (
                 {id}, {workspace_id}, {fa_id}, {start}, {end},
                 {beginning_balance}, {ending_balance}, 'in_progress'
             )
             RETURNING id, workspace_id, financial_account_id, statement_start_date, statement_end_date,
                       beginning_balance, statement_ending_balance, cleared_balance, uncleared_total,
                       status, completed_at, completed_by, reopened_at, reopened_by, cancelled_at, cancelled_by,
                       created_at, updated_at"
        )
        .insert_returning_as()
        .await?
        .ok_or_else(|| laravel::Error::msg("Failed to create reconciliation"))?;

        ReconciliationUpdated {
            workspace_id,
            reconciliation_id: rec.id,
            financial_account_id: rec.financial_account_id,
            action: "created".into(),
            occurred_at: now_iso8601(),
        }
        .dispatch()
        .await?;

        Ok(rec)
    }

    pub async fn add_statement_lines(
        workspace_id: Uuid,
        reconciliation_id: Uuid,
        lines: Vec<StatementLineInput>,
    ) -> laravel::Result<Vec<StatementLine>> {
        let lines = lines.into_iter().map(Ok).collect();
        let imported = Self::import_statement_lines(workspace_id, reconciliation_id, lines).await?;
        match imported.errors.into_iter().next() {
            Some(error) => Err(laravel::Error::msg(error.message)),
            None => Ok(imported.statement_lines),
        }
    }

    /// Adds the lines that can be added, and says for each of the others why it was left out.
    pub async fn import_statement_lines(
        workspace_id: Uuid,
        reconciliation_id: Uuid,
        lines: Vec<laravel::Result<StatementLineInput>>,
    ) -> laravel::Result<ImportedStatementLines> {
        assert_operational_write_allowed(workspace_id).await?;
        if lines.is_empty() {
            return Err(laravel::Error::msg("At least one statement line is required"));
        }

        let rec = Self::fetch_reconciliation_for_update(workspace_id, reconciliation_id).await?;
        if rec.status != "in_progress" {
            return Err(laravel::Error::msg(
                "Statement lines can only be added to an in-progress reconciliation",
            ));
        }

        let mut imported = ImportedStatementLines::default();
        for (index, line) in lines.into_iter().enumerate() {
            let item = async { Self::insert_statement_line(workspace_id, reconciliation_id, line?).await };
            match batch_item::run(item).await? {
                Ok(line) => imported.statement_lines.push(line),
                Err(error) => imported.errors.push(StatementLineError {
                    index,
                    message: batch_item::failure_message(error),
                }),
            }
        }
        if imported.statement_lines.is_empty() {
            return Ok(imported);
        }

        ReconciliationUpdated {
            workspace_id,
            reconciliation_id: rec.id,
            financial_account_id: rec.financial_account_id,
            action: "statement_lines_added".into(),
            occurred_at: now_iso8601(),
        }
        .dispatch()
        .await?;

        Ok(imported)
    }

    async fn insert_statement_line(
        workspace_id: Uuid,
        reconciliation_id: Uuid,
        line: StatementLineInput,
    ) -> laravel::Result<StatementLine> {
        PeriodCloseService::assert_date_open(workspace_id, line.transaction_date).await?;
        let description = line.description.trim().to_string();
        if description.is_empty() {
            return Err(laravel::Error::msg("Statement line description cannot be empty"));
        }
        if line.amount == Decimal::from(0) {
            return Err(laravel::Error::msg("Statement line amount cannot be zero"));
        }

        let id = str::uuid();
        let tx_date = line.transaction_date;
        let reference = line.reference;
        let amount = line.amount;
        let external_id = line.external_id;
        let bbox = line.bbox.map(|b| json!(b));
        let page = line.page;
        if let Some(p) = page
            && p < 0
        {
            return Err(laravel::Error::msg("Statement line page must be >= 0"));
        }

        db::query!(
            "INSERT INTO statement_lines (
                 id, workspace_id, reconciliation_id, transaction_date, description,
                 reference, amount, external_id, is_ignored, bbox, page
             )
             VALUES (
                 {id}, {workspace_id}, {reconciliation_id}, {tx_date}, {description},
                 {reference}, {amount}, {external_id}, FALSE, {bbox}, {page}
             )
             RETURNING id, workspace_id, reconciliation_id, transaction_date, description,
                       reference, amount, external_id, is_ignored, bbox, page, created_at, updated_at"
        )
        .insert_returning_as()
        .await?
        .ok_or_else(|| laravel::Error::msg("Failed to insert statement line"))
    }

    pub async fn add_extracted_statement_lines(
        workspace_id: Uuid,
        reconciliation_id: Uuid,
        extraction_id: Uuid,
        lines: Vec<ExtractedStatementLineInput>,
    ) -> laravel::Result<Vec<StatementLine>> {
        let outcomes =
            Self::add_extracted_statement_lines_with_outcomes(workspace_id, reconciliation_id, extraction_id, lines)
                .await?;
        Ok(outcomes.into_iter().map(|outcome| outcome.line).collect())
    }

    pub async fn add_extracted_statement_lines_with_outcomes(
        workspace_id: Uuid,
        reconciliation_id: Uuid,
        extraction_id: Uuid,
        lines: Vec<ExtractedStatementLineInput>,
    ) -> laravel::Result<Vec<ExtractedStatementLineOutcome>> {
        assert_operational_write_allowed(workspace_id).await?;
        if lines.is_empty() {
            return Err(laravel::Error::msg("At least one statement line is required"));
        }

        let rec = Self::fetch_reconciliation_for_update(workspace_id, reconciliation_id).await?;
        if rec.status != "in_progress" {
            return Err(laravel::Error::msg(
                "Statement lines can only be added to an in-progress reconciliation",
            ));
        }

        let mut outcomes = Vec::with_capacity(lines.len());
        for line in lines {
            PeriodCloseService::assert_date_open(workspace_id, line.transaction_date).await?;
            let description = line.description.trim().to_string();
            if description.is_empty() {
                return Err(laravel::Error::msg("Statement line description cannot be empty"));
            }
            if line.amount == Decimal::from(0) {
                return Err(laravel::Error::msg("Statement line amount cannot be zero"));
            }
            if line.transaction_date < rec.statement_start_date || line.transaction_date > rec.statement_end_date {
                return Err(laravel::Error::msg(
                    "Extracted statement line date is outside the reconciliation statement period",
                ));
            }
            if line.confidence < Decimal::from(0) || line.confidence > Decimal::from(1) {
                return Err(laravel::Error::msg(
                    "Extracted statement line confidence must be between 0 and 1",
                ));
            }
            if let Some(page) = line.page
                && page < 0
            {
                return Err(laravel::Error::msg("Statement line page must be >= 0"));
            }

            let id = str::uuid();
            let tx_date = line.transaction_date;
            let reference = line.reference;
            let amount = line.amount;
            let external_id = line.external_id;
            let bbox = line.bbox.map(|b| json!(b));
            let page = line.page;
            let confidence = line.confidence;

            if let Some(external_id) = external_id.as_deref() {
                #[derive(db::FromRow)]
                struct ExistingExtractedLine {
                    id: Uuid,
                    transaction_date: Date,
                    description: String,
                    reference: Option<String>,
                    amount: Decimal,
                    bbox: Option<serde_json::Value>,
                    page: Option<i32>,
                    confidence: Option<Decimal>,
                    extraction_id: Option<Uuid>,
                }

                let existing_rows: Vec<ExistingExtractedLine> = db::query!(
                    "SELECT id, transaction_date, description, reference, amount,
                            bbox, page, confidence, extraction_id
                     FROM statement_lines
                     WHERE workspace_id = {workspace_id}
                       AND reconciliation_id = {reconciliation_id}
                       AND external_id = {external_id}
                     ORDER BY id
                     LIMIT 2
                     FOR UPDATE"
                )
                .select_as()
                .await?;
                if existing_rows.len() > 1 {
                    return Err(laravel::Error::msg(format!(
                        "statement_line_external_id_conflict:{external_id}"
                    )));
                }
                if let Some(existing) = existing_rows.into_iter().next() {
                    // A line that stays when its statement is removed loses its place on the page.
                    let has_no_place = existing.bbox.is_none() && existing.page.is_none();
                    let same_semantics = existing.transaction_date == tx_date
                        && existing.description == description
                        && existing.reference == reference
                        && existing.amount == amount
                        && (has_no_place || (existing.bbox == bbox && existing.page == page))
                        && existing.confidence == Some(confidence.clone())
                        && existing.extraction_id == Some(extraction_id);
                    if !same_semantics {
                        return Err(laravel::Error::msg(format!(
                            "statement_line_external_id_conflict:{external_id}"
                        )));
                    }
                    let existing_id = existing.id;
                    if has_no_place && (bbox.is_some() || page.is_some()) {
                        db::query!(
                            "UPDATE statement_lines SET bbox = {bbox}, page = {page}, updated_at = now()
                             WHERE workspace_id = {workspace_id} AND id = {existing_id}"
                        )
                        .update()
                        .await?;
                    }
                    let line: StatementLine = db::query!(
                        "SELECT id, workspace_id, reconciliation_id, transaction_date, description,
                                reference, amount, external_id, is_ignored, bbox, page, created_at, updated_at
                         FROM statement_lines
                         WHERE workspace_id = {workspace_id} AND id = {existing_id}"
                    )
                    .select_one_as()
                    .await?
                    .ok_or_else(|| laravel::Error::msg("existing statement line disappeared during recognition"))?;
                    outcomes.push(ExtractedStatementLineOutcome {
                        line,
                        disposition: ExtractedStatementLineDisposition::Existing,
                    });
                    continue;
                }
            }

            let row: StatementLine = db::query!(
                "INSERT INTO statement_lines (
                     id, workspace_id, reconciliation_id, transaction_date, description,
                     reference, amount, external_id, is_ignored, bbox, page, confidence, extraction_id
                 )
                 VALUES (
                     {id}, {workspace_id}, {reconciliation_id}, {tx_date}, {description},
                     {reference}, {amount}, {external_id}, FALSE, {bbox}, {page}, {confidence}, {extraction_id}
                 )
                 RETURNING id, workspace_id, reconciliation_id, transaction_date, description,
                           reference, amount, external_id, is_ignored, bbox, page, created_at, updated_at"
            )
            .insert_returning_as()
            .await?
            .ok_or_else(|| laravel::Error::msg("Failed to insert statement line"))?;

            outcomes.push(ExtractedStatementLineOutcome {
                line: row,
                disposition: ExtractedStatementLineDisposition::Inserted,
            });
        }

        let action = if outcomes
            .iter()
            .any(|outcome| outcome.disposition == ExtractedStatementLineDisposition::Inserted)
        {
            "statement_lines_added"
        } else {
            "statement_lines_recognized"
        };
        ReconciliationUpdated {
            workspace_id,
            reconciliation_id: rec.id,
            financial_account_id: rec.financial_account_id,
            action: action.into(),
            occurred_at: now_iso8601(),
        }
        .dispatch()
        .await?;

        Ok(outcomes)
    }

    /// Matches a statement line to 1 (1:1) or N (split) posted journal lines on the linked
    /// ledger account. Rejects mixed-sign splits, ignored lines, and already-cleared journal lines.
    pub async fn match_statement_line(
        workspace_id: Uuid,
        actor_user_id: i64,
        reconciliation_id: Uuid,
        statement_line_id: Uuid,
        journal_line_ids: Vec<Uuid>,
    ) -> laravel::Result<Vec<ReconciliationMatch>> {
        let (replaced_journal_line_ids, created) = Self::apply_match(
            workspace_id,
            actor_user_id,
            reconciliation_id,
            statement_line_id,
            journal_line_ids,
            MatchSource::Person,
        )
        .await?;
        let journal_line_ids: Vec<Uuid> = created.iter().map(|m| m.journal_line_id).collect();
        Self::log_activity(
            workspace_id,
            actor_user_id,
            reconciliation_id,
            "reconciliation.matched",
            json!({
                "statement_line_id": statement_line_id,
                "journal_line_ids": journal_line_ids,
                "replaced_journal_line_ids": replaced_journal_line_ids,
            }),
        )
        .await?;
        Ok(created)
    }

    async fn log_activity(
        workspace_id: Uuid,
        actor_user_id: i64,
        reconciliation_id: Uuid,
        action: &str,
        metadata: Value,
    ) -> laravel::Result<()> {
        let log_id = str::uuid();
        db::query!(
            "INSERT INTO activity_logs (id, workspace_id, actor_user_id, action, entity_type, entity_id, metadata)
             VALUES ({log_id}, {workspace_id}, {actor_user_id}, {action}, 'reconciliation', {reconciliation_id}, {metadata})"
        )
        .insert()
        .await?;
        Ok(())
    }

    async fn announce_update(rec: &Reconciliation, action: &str) -> laravel::Result<()> {
        ReconciliationUpdated {
            workspace_id: rec.workspace_id,
            reconciliation_id: rec.id,
            financial_account_id: rec.financial_account_id,
            action: action.into(),
            occurred_at: now_iso8601(),
        }
        .dispatch()
        .await?;
        Ok(())
    }

    /// Returns the journal lines that the statement line was matched to before, and the new matches.
    async fn apply_match(
        workspace_id: Uuid,
        actor_user_id: i64,
        reconciliation_id: Uuid,
        statement_line_id: Uuid,
        journal_line_ids: Vec<Uuid>,
        source: MatchSource,
    ) -> laravel::Result<(Vec<Uuid>, Vec<ReconciliationMatch>)> {
        assert_operational_write_allowed(workspace_id).await?;
        if journal_line_ids.is_empty() {
            return Err(laravel::Error::msg("At least one journal_line_id is required to match"));
        }
        let unique_ids: HashSet<Uuid> = journal_line_ids.iter().copied().collect();
        if unique_ids.len() != journal_line_ids.len() {
            return Err(laravel::Error::msg("Duplicate journal_line_id in split match"));
        }

        let rec = Self::fetch_reconciliation_for_update(workspace_id, reconciliation_id).await?;
        if rec.status != "in_progress" {
            return Err(laravel::Error::msg("Only in-progress reconciliations can be matched"));
        }

        let fa = Self::fetch_financial_account(workspace_id, rec.financial_account_id).await?;
        let acct = Self::fetch_linked_account_info(workspace_id, fa.account_id).await?;

        let stmt_line: Option<StatementLine> = db::query!(
            "SELECT id, workspace_id, reconciliation_id, transaction_date, description,
                    reference, amount, external_id, is_ignored, bbox, page, created_at, updated_at
             FROM statement_lines
             WHERE id = {statement_line_id}
               AND reconciliation_id = {reconciliation_id}
               AND workspace_id = {workspace_id}
             FOR UPDATE"
        )
        .select_one_as()
        .await?;

        let Some(stmt_line) = stmt_line else {
            return Err(laravel::Error::msg("Statement line not found in reconciliation"));
        };
        if stmt_line.is_ignored {
            return Err(laravel::Error::msg(
                "Cannot match an ignored statement line; unignore it first",
            ));
        }

        Self::lock_matched_entries(
            workspace_id,
            reconciliation_id,
            Some(statement_line_id),
            &journal_line_ids,
        )
        .await?;

        // Release any previous matches on this statement line so re-matching is atomic.
        let replaced_journal_line_ids: Vec<Uuid> = db::query!(
            "DELETE FROM reconciliation_matches
             WHERE workspace_id = {workspace_id}
               AND reconciliation_id = {reconciliation_id}
               AND statement_line_id = {statement_line_id}
             RETURNING journal_line_id"
        )
        .delete_returning_all_as()
        .await?;

        let ws_currency = Self::fetch_workspace_functional_currency(workspace_id).await?;
        let use_foreign = fa.currency_code != ws_currency;

        let statement_amount = round_to_minor_units(&stmt_line.amount, &fa.currency_code);
        let expected_positive = statement_amount > Decimal::from(0);
        let mut matched_signed_sum = Decimal::from(0);
        let mut resolved: Vec<(Uuid, Decimal)> = Vec::with_capacity(journal_line_ids.len());
        let left_out = Self::left_out_lines(workspace_id, fa.id).await?;

        for jl_id in &journal_line_ids {
            let jl: Option<CandidateJournalLine> = db::query!(
                "SELECT jl.id, jl.account_id, jl.currency_code, jl.debit, jl.credit,
                        jl.foreign_debit, jl.foreign_credit, jh.entry_date, jh.status
                 FROM journal_lines jl
                 INNER JOIN journal_headers jh ON jh.id = jl.journal_header_id
                 WHERE jl.id = {jl_id} AND jl.workspace_id = {workspace_id}"
            )
            .select_one_as()
            .await?;

            let Some(jl) = jl else {
                return Err(laravel::Error::msg(format!(
                    "Journal line {jl_id} not found in workspace"
                )));
            };
            if jl.status != "posted" {
                return Err(laravel::Error::msg("Only posted journal lines can be reconciled"));
            }
            if left_out.contains(&jl.id) {
                return Err(laravel::Error::msg(
                    "This entry was corrected. Match the entry that replaced it.",
                ));
            }
            if jl.entry_date > rec.statement_end_date {
                return Err(laravel::Error::msg(format!(
                    "Journal line entry date ({}) is after the reconciliation statement end date ({})",
                    jl.entry_date, rec.statement_end_date
                )));
            }
            if jl.account_id != fa.account_id {
                return Err(laravel::Error::msg(
                    "Journal line account does not match the financial account's linked ledger account",
                ));
            }
            if use_foreign && jl.currency_code != fa.currency_code {
                return Err(laravel::Error::msg(format!(
                    "Journal line currency ({}) does not match foreign financial account currency ({})",
                    jl.currency_code, fa.currency_code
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
                return Err(laravel::Error::msg(
                    "This entry is already matched to another statement line",
                ));
            }

            let ledger_amount = if use_foreign {
                signed_impact(&acct.normal_balance, jl.foreign_debit, jl.foreign_credit)
            } else {
                signed_impact(&acct.normal_balance, jl.debit, jl.credit)
            };
            let impact = round_to_minor_units(&ledger_amount, &fa.currency_code);
            if impact == Decimal::from(0) {
                return Err(laravel::Error::msg("Journal line has zero net impact"));
            }
            let line_positive = impact > Decimal::from(0);
            if line_positive != expected_positive {
                return Err(laravel::Error::msg(
                    "Mixed-sign split or opposite-direction match rejected: every matched journal line must share the statement line's sign",
                ));
            }

            matched_signed_sum += impact;
            resolved.push((jl.id, ledger_amount.abs()));
        }

        if matched_signed_sum != statement_amount {
            return Err(laravel::Error::msg(format!(
                "Matched journal lines total ({matched_signed_sum}) does not equal statement line amount ({statement_amount})"
            )));
        }

        let match_source = source.as_str();
        let mut created = Vec::with_capacity(resolved.len());
        for (jl_id, abs_amount) in resolved {
            let id = str::uuid();
            let row: ReconciliationMatch = db::query!(
                "INSERT INTO reconciliation_matches (
                     id, workspace_id, reconciliation_id, statement_line_id, journal_line_id,
                     matched_amount, matched_by, match_source
                 )
                 VALUES (
                     {id}, {workspace_id}, {reconciliation_id}, {statement_line_id}, {jl_id},
                     {abs_amount}, {actor_user_id}, {match_source}
                 )
                 RETURNING id, workspace_id, reconciliation_id, statement_line_id, journal_line_id,
                           matched_amount, matched_by, match_source, created_at"
            )
            .insert_returning_as()
            .await?
            .ok_or_else(|| laravel::Error::msg("Failed to record reconciliation match"))?;
            created.push(row);
        }

        ReconciliationUpdated {
            workspace_id,
            reconciliation_id: rec.id,
            financial_account_id: rec.financial_account_id,
            action: "matched".into(),
            occurred_at: now_iso8601(),
        }
        .dispatch()
        .await?;

        Ok((replaced_journal_line_ids, created))
    }

    /// Locks the entries of these lines in the order of their IDs, so that none is voided or amended before the
    /// matches are saved.
    async fn lock_entries(workspace_id: Uuid, journal_line_ids: &[Uuid]) -> laravel::Result<()> {
        if journal_line_ids.is_empty() {
            return Ok(());
        }
        db::query!(
            "SELECT id
             FROM journal_headers
             WHERE workspace_id = {workspace_id}
               AND id IN (
                   SELECT journal_header_id
                   FROM journal_lines
                   WHERE workspace_id = {workspace_id} AND id IN ({...journal_line_ids})
               )
             ORDER BY id
             FOR SHARE"
        )
        .statement()
        .await?;
        Ok(())
    }

    /// Locks the entries that the reconciliation, or one statement line of it, is matched to, and those of the new lines
    /// that a match is about to use. The caller holds the lock of the reconciliation, so only a
    /// correction can still change a match: it moves it to another entry. When that happened during the wait, the locks
    /// are given back and the entries of now are locked, so that all are locked in the order of their IDs.
    async fn lock_matched_entries(
        workspace_id: Uuid,
        reconciliation_id: Uuid,
        statement_line_id: Option<Uuid>,
        new_line_ids: &[Uuid],
    ) -> laravel::Result<()> {
        let matched_lines = async || -> laravel::Result<Vec<Uuid>> {
            db::query!(
                "SELECT journal_line_id
                 FROM reconciliation_matches
                 WHERE workspace_id = {workspace_id}
                   AND reconciliation_id = {reconciliation_id}
                   AND statement_line_id = COALESCE({statement_line_id}, statement_line_id)
                 ORDER BY id"
            )
            .select_as()
            .await
        };
        for _ in 0..3 {
            let mut savepoint = db::begin().await?;
            let unchanged = savepoint
                .scope(async |_| {
                    let matched = matched_lines().await?;
                    Self::lock_entries(workspace_id, &[&matched, new_line_ids].concat()).await?;
                    Ok(matched_lines().await? == matched)
                })
                .await?;
            if unchanged {
                return savepoint.commit().await;
            }
            savepoint.rollback().await?;
        }
        laravel::abort!(
            409,
            "Someone else is correcting a matched entry at the same moment. Try again."
        )
    }

    /// Moves the matches of an entry to the entry that replaces it, and refuses when one fits no line of it. The caller
    /// holds the lock of the original entry, so no match of it can appear or be released.
    pub(crate) async fn move_matches_to_replacement(
        workspace_id: Uuid,
        actor_user_id: i64,
        original_lines: &[JournalLine],
        replacement: &JournalWithLines,
    ) -> laravel::Result<()> {
        for (matched, new_line) in Self::fit_matches(workspace_id, original_lines, Some(replacement)).await? {
            let Some(new_line_id) = new_line else {
                return Err(laravel::Error::msg(
                    "This entry is matched in an open reconciliation. Unmatch it first.",
                ));
            };
            Self::move_match(workspace_id, actor_user_id, &matched, new_line_id).await?;
        }
        Ok(())
    }

    /// Moves the matches of an entry that a card took back to the entry that the card posted instead. A statement line
    /// whose match fits no line of it, or has no such entry, is open again. A finished reconciliation keeps its matches.
    /// The caller holds the lock of the original entry.
    pub(crate) async fn move_or_release_matches(
        workspace_id: Uuid,
        actor_user_id: i64,
        original_lines: &[JournalLine],
        replacement: Option<&JournalWithLines>,
    ) -> laravel::Result<()> {
        let matches = Self::fit_matches(workspace_id, original_lines, replacement).await?;
        let released: BTreeSet<(Uuid, Uuid)> = matches
            .iter()
            .filter(|(_, new_line)| new_line.is_none())
            .map(|(matched, _)| (matched.reconciliation_id, matched.statement_line_id))
            .collect();
        for (matched, new_line) in &matches {
            if let Some(new_line_id) = new_line
                && !released.contains(&(matched.reconciliation_id, matched.statement_line_id))
            {
                Self::move_match(workspace_id, actor_user_id, matched, *new_line_id).await?;
            }
        }
        for (reconciliation_id, statement_line_id) in released {
            Self::release_statement_line(workspace_id, actor_user_id, reconciliation_id, statement_line_id).await?;
            let rec = Self::fetch_reconciliation(workspace_id, reconciliation_id).await?;
            Self::announce_update(&rec, "unmatched").await?;
        }
        Ok(())
    }

    /// The lines on a bank account that no bank line can be matched to. For each correction the first of these holds:
    ///
    /// 1. The new line has the amount and the date of the old one, so it stands in for it: the old line and its
    ///    take-back are left out, whatever the date of the take-back.
    /// 2. The old line and its take-back have the same date: these two are left out.
    /// 3. The take-back and the new line cancel on the same date: these two are left out.
    ///
    /// A matched line is never left out. Every line that is not left out can be matched.
    pub(crate) async fn left_out_lines(
        workspace_id: Uuid,
        financial_account_id: Uuid,
    ) -> laravel::Result<HashSet<Uuid>> {
        let lines: Vec<CorrectedLine> = db::query!(
            "SELECT jl.id, jh.id AS journal_id,
                    COALESCE(jh.reverses_journal_id, replaced.reversed_by_journal_id) AS follows,
                    jh.entry_date,
                    CASE WHEN fa.currency_code <> w.functional_currency THEN jl.currency_code
                         ELSE w.functional_currency END AS currency_code,
                    CASE WHEN fa.currency_code <> w.functional_currency THEN jl.foreign_debit - jl.foreign_credit
                         ELSE jl.debit - jl.credit END AS amount,
                    EXISTS (SELECT 1 FROM reconciliation_matches rm WHERE rm.journal_line_id = jl.id) AS is_matched
             FROM financial_accounts fa
             INNER JOIN workspaces w ON w.id = fa.workspace_id
             INNER JOIN journal_lines jl ON jl.workspace_id = fa.workspace_id AND jl.account_id = fa.account_id
             INNER JOIN journal_headers jh ON jh.id = jl.journal_header_id
             LEFT JOIN journal_headers replaced ON replaced.id = jh.replaces_journal_id
             WHERE fa.workspace_id = {workspace_id}
               AND fa.id = {financial_account_id}
               AND jh.status = 'posted'
               AND (jh.reverses_journal_id IS NOT NULL
                    OR jh.reversed_by_journal_id IS NOT NULL
                    OR jh.replaces_journal_id IS NOT NULL)
             ORDER BY jl.line_number"
        )
        .select_as()
        .await?;

        let mut entries: HashMap<Uuid, Vec<&CorrectedLine>> = HashMap::new();
        for line in &lines {
            entries.entry(line.journal_id).or_default().push(line);
        }
        let followers: HashMap<Uuid, Uuid> = lines
            .iter()
            .filter_map(|line| Some((line.follows?, line.journal_id)))
            .collect();
        let mut left_out = HashSet::new();
        for (first, entry) in &entries {
            if entry[0].follows.is_some_and(|before| entries.contains_key(&before)) {
                continue;
            }
            // An entry can be corrected again and again. The oldest correction goes first, and a line that it leaves out
            // has no part in the next one.
            let mut old = entry.clone();
            let mut next = followers.get(first);
            while let Some(take_back) = next {
                let new_entry = followers.get(take_back);
                let mut back = entries[take_back].clone();
                let mut new = new_entry.map(|id| entries[id].clone()).unwrap_or_default();
                next = new_entry.and_then(|id| followers.get(id));
                let mut following = new.clone();
                old.retain(|line| !line.is_matched);
                back.retain(|line| !line.is_matched);

                old.retain(|line| {
                    let Some(position) = back.iter().position(|back| back.cancels(line)) else {
                        return true;
                    };
                    // The new line that took over the match comes before an equal one.
                    let stands_in = take_line(&mut new, |new| new.is_matched && new.stands_in_for(line))
                        .or_else(|| take_line(&mut new, |new| new.stands_in_for(line)));
                    if stands_in.is_some() {
                        left_out.extend([line.id, back.remove(position).id]);
                    }
                    stands_in.is_none()
                });
                for line in old {
                    if let Some(back) = take_line(&mut back, |back| back.cancels_on_the_same_day(line)) {
                        left_out.extend([line.id, back.id]);
                    }
                }
                for line in back {
                    if let Some(new) = take_line(&mut new, |new| !new.is_matched && new.cancels_on_the_same_day(line)) {
                        left_out.extend([line.id, new.id]);
                    }
                }
                following.retain(|line| !left_out.contains(&line.id));
                old = following;
            }
        }
        Ok(left_out)
    }

    /// The matches of an entry outside finished reconciliations, each with the line of the replacement that it fits.
    async fn fit_matches(
        workspace_id: Uuid,
        original_lines: &[JournalLine],
        replacement: Option<&JournalWithLines>,
    ) -> laravel::Result<Vec<(MatchToMove, Option<Uuid>)>> {
        let original_line_ids: Vec<Uuid> = original_lines.iter().map(|line| line.id).collect();
        let matches: Vec<MatchToMove> = db::query!(
            "SELECT rm.id, rm.reconciliation_id, rm.statement_line_id, rm.journal_line_id,
                    r.statement_end_date,
                    fa.currency_code <> w.functional_currency AS in_foreign_currency,
                    jl.account_id, jl.currency_code, jl.debit, jl.credit, jl.foreign_debit, jl.foreign_credit
             FROM reconciliation_matches rm
             INNER JOIN journal_lines jl ON jl.id = rm.journal_line_id
             INNER JOIN reconciliations r ON r.id = rm.reconciliation_id
             INNER JOIN financial_accounts fa ON fa.id = r.financial_account_id
             INNER JOIN workspaces w ON w.id = rm.workspace_id
             WHERE rm.workspace_id = {workspace_id} AND jl.id IN ({...original_line_ids})
               AND r.status <> 'completed'
             ORDER BY jl.line_number"
        )
        .select_as()
        .await?;

        let Some(replacement) = replacement else {
            return Ok(matches.into_iter().map(|matched| (matched, None)).collect());
        };
        // The second of several equal lines moves to the second equal one. Only then do the others take what is left.
        let same_lines: Vec<Option<&JournalLine>> = matches
            .iter()
            .map(|matched| {
                let mut equal_lines = original_lines.iter().filter(|line| matched.fits(line));
                let rank = equal_lines.position(|line| line.id == matched.journal_line_id)?;
                replacement.lines.iter().filter(|line| matched.fits(line)).nth(rank)
            })
            .collect();
        let mut free_lines: Vec<&JournalLine> = replacement
            .lines
            .iter()
            .filter(|line| !same_lines.iter().flatten().any(|taken| taken.id == line.id))
            .collect();
        Ok(matches
            .into_iter()
            .zip(same_lines)
            .map(|(matched, same_line)| {
                let fitting = same_line.or_else(|| {
                    let position = free_lines.iter().position(|line| matched.fits(line))?;
                    Some(free_lines.remove(position))
                });
                let new_line_id = fitting
                    .filter(|_| replacement.header.entry_date <= matched.statement_end_date)
                    .map(|line| line.id);
                (matched, new_line_id)
            })
            .collect())
    }

    async fn move_match(
        workspace_id: Uuid,
        actor_user_id: i64,
        matched: &MatchToMove,
        new_line_id: Uuid,
    ) -> laravel::Result<()> {
        let match_id = matched.id;
        db::query!(
            "UPDATE reconciliation_matches SET journal_line_id = {new_line_id}
             WHERE id = {match_id} AND workspace_id = {workspace_id}"
        )
        .update()
        .await?;
        Self::log_activity(
            workspace_id,
            actor_user_id,
            matched.reconciliation_id,
            "reconciliation.match_moved",
            json!({
                "statement_line_id": matched.statement_line_id,
                "from_journal_line_id": matched.journal_line_id,
                "to_journal_line_id": new_line_id,
            }),
        )
        .await?;
        let rec = Self::fetch_reconciliation(workspace_id, matched.reconciliation_id).await?;
        Self::announce_update(&rec, "match_moved").await
    }

    /// Removes every match of a statement line, and returns how many. The caller holds the lock of a matched entry, or of the reconciliation.
    async fn release_statement_line(
        workspace_id: Uuid,
        actor_user_id: i64,
        reconciliation_id: Uuid,
        statement_line_id: Uuid,
    ) -> laravel::Result<u64> {
        let removed = db::query!(
            "DELETE FROM reconciliation_matches
             WHERE workspace_id = {workspace_id}
               AND reconciliation_id = {reconciliation_id}
               AND statement_line_id = {statement_line_id}"
        )
        .delete()
        .await?;
        if removed > 0 {
            Self::log_activity(
                workspace_id,
                actor_user_id,
                reconciliation_id,
                "reconciliation.unmatched",
                json!({ "statement_line_id": statement_line_id, "removed_matches": removed }),
            )
            .await?;
        }
        Ok(removed)
    }

    pub async fn unmatch_statement_line(
        workspace_id: Uuid,
        actor_user_id: i64,
        reconciliation_id: Uuid,
        statement_line_id: Uuid,
    ) -> laravel::Result<u64> {
        assert_operational_write_allowed(workspace_id).await?;
        let rec = Self::fetch_reconciliation_for_update(workspace_id, reconciliation_id).await?;
        if rec.status != "in_progress" {
            return Err(laravel::Error::msg("Only in-progress reconciliations can be unmatched"));
        }

        Self::lock_matched_entries(workspace_id, reconciliation_id, Some(statement_line_id), &[]).await?;
        let removed =
            Self::release_statement_line(workspace_id, actor_user_id, reconciliation_id, statement_line_id).await?;

        ReconciliationUpdated {
            workspace_id,
            reconciliation_id: rec.id,
            financial_account_id: rec.financial_account_id,
            action: "unmatched".into(),
            occurred_at: now_iso8601(),
        }
        .dispatch()
        .await?;

        Ok(removed)
    }

    /// Marks a statement line ignored/unignored. Ignoring releases any existing clearing claims
    /// in the same transaction so the journal line(s) are immediately available again.
    pub async fn set_statement_line_ignored(
        workspace_id: Uuid,
        actor_user_id: i64,
        reconciliation_id: Uuid,
        statement_line_id: Uuid,
        ignored: bool,
    ) -> laravel::Result<StatementLine> {
        assert_operational_write_allowed(workspace_id).await?;
        let rec = Self::fetch_reconciliation_for_update(workspace_id, reconciliation_id).await?;
        if rec.status != "in_progress" {
            return Err(laravel::Error::msg(
                "Only in-progress reconciliations can ignore or unignore statement lines",
            ));
        }

        let removed_matches = if ignored {
            Self::lock_matched_entries(workspace_id, reconciliation_id, Some(statement_line_id), &[]).await?;
            db::query!(
                "DELETE FROM reconciliation_matches
                 WHERE workspace_id = {workspace_id}
                   AND reconciliation_id = {reconciliation_id}
                   AND statement_line_id = {statement_line_id}"
            )
            .delete()
            .await?
        } else {
            0
        };

        let updated: StatementLine = db::query!(
            "UPDATE statement_lines
             SET is_ignored = {ignored}, updated_at = now()
             WHERE id = {statement_line_id}
               AND reconciliation_id = {reconciliation_id}
               AND workspace_id = {workspace_id}
             RETURNING id, workspace_id, reconciliation_id, transaction_date, description,
                       reference, amount, external_id, is_ignored, bbox, page, created_at, updated_at"
        )
        .update_returning_as()
        .await?
        .ok_or_else(|| laravel::Error::msg("Statement line not found in reconciliation"))?;

        Self::log_activity(
            workspace_id,
            actor_user_id,
            reconciliation_id,
            if ignored {
                "reconciliation.ignored"
            } else {
                "reconciliation.unignored"
            },
            json!({ "statement_line_id": statement_line_id, "removed_matches": removed_matches }),
        )
        .await?;

        ReconciliationUpdated {
            workspace_id,
            reconciliation_id: rec.id,
            financial_account_id: rec.financial_account_id,
            action: if ignored { "ignored" } else { "unignored" }.into(),
            occurred_at: now_iso8601(),
        }
        .dispatch()
        .await?;

        Ok(updated)
    }

    /// The closing balance of the account's last finalized statement that ends on or before `start`.
    pub(crate) async fn previous_closing_balance(
        workspace_id: Uuid,
        financial_account_id: Uuid,
        start: Date,
        except: Option<Uuid>,
    ) -> laravel::Result<Option<Decimal>> {
        db::query!(
            "SELECT statement_ending_balance
             FROM reconciliations
             WHERE workspace_id = {workspace_id}
               AND financial_account_id = {financial_account_id}
               AND id IS DISTINCT FROM {except}
               AND status = 'completed'
               AND statement_end_date <= {start}
             ORDER BY statement_end_date DESC, completed_at DESC
             LIMIT 1"
        )
        .scalar()
        .await
    }

    /// The period of the account's first finalized statement after `rec`.
    pub(crate) async fn later_finalized_period(
        workspace_id: Uuid,
        rec: &Reconciliation,
    ) -> laravel::Result<Option<(Date, Date)>> {
        let (id, fa_id, end) = (rec.id, rec.financial_account_id, rec.statement_end_date);
        db::query!(
            "SELECT statement_start_date, statement_end_date
             FROM reconciliations
             WHERE workspace_id = {workspace_id}
               AND financial_account_id = {fa_id}
               AND id <> {id}
               AND status = 'completed'
               AND statement_end_date > {end}
             ORDER BY statement_end_date
             LIMIT 1"
        )
        .select_one_as()
        .await
    }

    pub async fn finalize(
        workspace_id: Uuid,
        actor_user_id: i64,
        reconciliation_id: Uuid,
    ) -> laravel::Result<Reconciliation> {
        Self::finalize_with_opening_reason(workspace_id, actor_user_id, reconciliation_id, None).await
    }

    /// Finalizes a reconciliation iff `beginning_balance + SUM(cleared_ledger_lines) == statement_ending_balance`
    /// and each statement line is matched or ignored. An opening balance other than the previous statement's
    /// closing balance needs a reason, which is kept in the activity log.
    pub async fn finalize_with_opening_reason(
        workspace_id: Uuid,
        actor_user_id: i64,
        reconciliation_id: Uuid,
        opening_reason: Option<&str>,
    ) -> laravel::Result<Reconciliation> {
        assert_operational_write_allowed(workspace_id).await?;
        let rec = Self::fetch_reconciliation_for_update(workspace_id, reconciliation_id).await?;
        if rec.status != "in_progress" {
            return Err(laravel::Error::msg("Only in-progress reconciliations can be finalized"));
        }

        PeriodCloseService::assert_date_open(workspace_id, rec.statement_end_date).await?;

        let fa = Self::fetch_financial_account(workspace_id, rec.financial_account_id).await?;
        let acct = Self::fetch_linked_account_info(workspace_id, fa.account_id).await?;
        let ws_currency = Self::fetch_workspace_functional_currency(workspace_id).await?;
        let use_foreign = fa.currency_code != ws_currency;

        Self::lock_matched_entries(workspace_id, reconciliation_id, None, &[]).await?;
        let end = rec.statement_end_date;
        let late_entry: Option<(String, Date)> = db::query!(
            "SELECT jh.entry_number, jh.entry_date
             FROM reconciliation_matches rm
             JOIN journal_lines jl ON jl.id = rm.journal_line_id
             JOIN journal_headers jh ON jh.id = jl.journal_header_id
             WHERE rm.workspace_id = {workspace_id}
               AND rm.reconciliation_id = {reconciliation_id}
               AND jh.entry_date > {end}
             ORDER BY jh.entry_date, jh.entry_number
             LIMIT 1"
        )
        .select_one_as()
        .await?;
        if let Some((number, date)) = late_entry {
            return Err(laravel::Error::msg(format!(
                "Entry {number} is dated {date}, after the end of the statement ({end}). Unmatch it first."
            )));
        }

        let cleared_delta = Self::compute_cleared_delta(
            workspace_id,
            reconciliation_id,
            &fa,
            &acct.normal_balance,
            use_foreign,
            true,
        )
        .await?;
        let cleared_balance = rec.beginning_balance.clone() + cleared_delta;
        let difference = round_to_minor_units(&rec.statement_ending_balance, &fa.currency_code)
            - round_to_minor_units(&cleared_balance, &fa.currency_code);

        if difference != Decimal::from(0) {
            return Err(laravel::Error::msg(format!(
                "Reconciliation does not balance: cleared_balance ({cleared_balance}) != statement_ending_balance ({}) (difference: {difference})",
                rec.statement_ending_balance
            )));
        }

        let open_lines: i64 = db::query!(
            "SELECT COUNT(*)::bigint
             FROM statement_lines sl
             WHERE sl.workspace_id = {workspace_id}
               AND sl.reconciliation_id = {reconciliation_id}
               AND sl.is_ignored = FALSE
               AND NOT EXISTS (
                   SELECT 1 FROM reconciliation_matches rm WHERE rm.statement_line_id = sl.id
               )"
        )
        .scalar()
        .await?
        .unwrap_or(0);
        if open_lines > 0 {
            let lines = if open_lines == 1 {
                "statement line is"
            } else {
                "statement lines are"
            };
            return Err(laravel::Error::msg(format!(
                "{open_lines} {lines} neither matched nor ignored; match or ignore each line before finalizing"
            )));
        }

        let opening = round_to_minor_units(&rec.beginning_balance, &fa.currency_code);
        let differing_closing = Self::previous_closing_balance(
            workspace_id,
            rec.financial_account_id,
            rec.statement_start_date,
            Some(reconciliation_id),
        )
        .await?
        .map(|closing| round_to_minor_units(&closing, &fa.currency_code))
        .filter(|closing| *closing != opening);
        let opening_reason = opening_reason.map(str::trim).filter(|reason| !reason.is_empty());
        if let Some(closing) = &differing_closing
            && opening_reason.is_none()
        {
            return Err(laravel::Error::msg(format!(
                "The opening balance ({opening}) differs from the closing balance of the previous reconciliation ({closing}); give a reason to finalize"
            )));
        }

        let uncleared_total = Self::compute_uncleared_total(
            workspace_id,
            &fa,
            rec.statement_end_date,
            &acct.normal_balance,
            use_foreign.then_some(fa.currency_code.as_str()),
        )
        .await?;

        let finalized: Reconciliation = db::query!(
            "UPDATE reconciliations
             SET status = 'completed',
                 cleared_balance = {cleared_balance},
                 uncleared_total = {uncleared_total},
                 completed_at = now(),
                 completed_by = {actor_user_id},
                 updated_at = now()
             WHERE id = {reconciliation_id} AND workspace_id = {workspace_id}
             RETURNING id, workspace_id, financial_account_id, statement_start_date, statement_end_date,
                       beginning_balance, statement_ending_balance, cleared_balance, uncleared_total,
                       status, completed_at, completed_by, reopened_at, reopened_by, cancelled_at, cancelled_by,
                       created_at, updated_at"
        )
        .update_returning_as()
        .await?
        .ok_or_else(|| laravel::Error::msg("Reconciliation not found"))?;

        let log_id = str::uuid();
        let mut meta = json!({
            "financial_account_id": finalized.financial_account_id,
            "statement_end_date": finalized.statement_end_date.to_string(),
            "cleared_balance": cleared_balance.to_string(),
            "uncleared_total": uncleared_total.to_string(),
        });
        if let Some(closing) = differing_closing {
            meta["opening_balance"] = json!(opening.to_string());
            meta["previous_closing_balance"] = json!(closing.to_string());
            meta["opening_balance_reason"] = json!(opening_reason);
        }
        db::query!(
            "INSERT INTO activity_logs (id, workspace_id, actor_user_id, action, entity_type, entity_id, metadata)
             VALUES ({log_id}, {workspace_id}, {actor_user_id}, 'reconciliation.finalized', 'reconciliation', {reconciliation_id}, {meta})"
        )
        .insert()
        .await?;

        ReconciliationFinalized {
            workspace_id,
            reconciliation_id: finalized.id,
            financial_account_id: finalized.financial_account_id,
            statement_end_date: finalized.statement_end_date.to_string(),
            cleared_balance: cleared_balance.to_string(),
            occurred_at: now_iso8601(),
        }
        .dispatch()
        .await?;

        Ok(finalized)
    }

    pub async fn reopen(
        workspace_id: Uuid,
        actor_user_id: i64,
        reconciliation_id: Uuid,
        reason: &str,
    ) -> laravel::Result<Reconciliation> {
        assert_operational_write_allowed(workspace_id).await?;
        let reason = reason.trim();
        if reason.is_empty() {
            return Err(laravel::Error::msg("A reason is required to reopen a reconciliation"));
        }

        let rec = Self::fetch_reconciliation_for_update(workspace_id, reconciliation_id).await?;
        if rec.status != "completed" {
            return Err(laravel::Error::msg("Only finalized reconciliations can be reopened"));
        }

        PeriodCloseService::assert_date_open(workspace_id, rec.statement_end_date).await?;

        let reopened: Reconciliation = db::query!(
            "UPDATE reconciliations
             SET status = 'in_progress',
                 reopened_at = now(),
                 reopened_by = {actor_user_id},
                 updated_at = now()
             WHERE id = {reconciliation_id} AND workspace_id = {workspace_id}
             RETURNING id, workspace_id, financial_account_id, statement_start_date, statement_end_date,
                       beginning_balance, statement_ending_balance, cleared_balance, uncleared_total,
                       status, completed_at, completed_by, reopened_at, reopened_by, cancelled_at, cancelled_by,
                       created_at, updated_at"
        )
        .update_returning_as()
        .await?
        .ok_or_else(|| laravel::Error::msg("Reconciliation not found"))?;

        let log_id = str::uuid();
        let meta = json!({ "reason": reason });
        db::query!(
            "INSERT INTO activity_logs (id, workspace_id, actor_user_id, action, entity_type, entity_id, metadata)
             VALUES ({log_id}, {workspace_id}, {actor_user_id}, 'reconciliation.reopened', 'reconciliation', {reconciliation_id}, {meta})"
        )
        .insert()
        .await?;

        ReconciliationUpdated {
            workspace_id,
            reconciliation_id: reopened.id,
            financial_account_id: reopened.financial_account_id,
            action: "reopened".into(),
            occurred_at: now_iso8601(),
        }
        .dispatch()
        .await?;

        Ok(reopened)
    }

    /// Ends a reconciliation that was started by mistake. Its matches are released and its statement is taken away, so
    /// that the account and the month can be started again. Its own lines stay to be read. No entry is changed.
    pub async fn cancel(
        workspace_id: Uuid,
        actor_user_id: i64,
        reconciliation_id: Uuid,
    ) -> laravel::Result<Reconciliation> {
        assert_operational_write_allowed(workspace_id).await?;
        let read_ids = lock_statement_reads(workspace_id, reconciliation_id).await?;
        let rec = Self::fetch_reconciliation_for_update(workspace_id, reconciliation_id).await?;
        if rec.status != "in_progress" {
            return Err(laravel::Error::msg("Only in-progress reconciliations can be cancelled"));
        }
        Self::assert_reads_are_locked(workspace_id, reconciliation_id, &read_ids).await?;

        delete_statement_pictures(workspace_id, reconciliation_id, actor_user_id, StatementEnd::Cancelled).await?;
        db::query!(
            "DELETE FROM reconciliation_statement_documents
             WHERE workspace_id = {workspace_id} AND reconciliation_id = {reconciliation_id}"
        )
        .delete()
        .await?;
        db::query!(
            "UPDATE statement_extractions
             SET reconciliation_id = NULL, updated_at = now()
             WHERE workspace_id = {workspace_id} AND reconciliation_id = {reconciliation_id}"
        )
        .update()
        .await?;

        Self::lock_matched_entries(workspace_id, reconciliation_id, None, &[]).await?;
        let released = db::query!(
            "DELETE FROM reconciliation_matches
             WHERE workspace_id = {workspace_id} AND reconciliation_id = {reconciliation_id}"
        )
        .delete()
        .await?;
        Self::clear_places_on_statement(workspace_id, reconciliation_id, None).await?;

        let cancelled: Reconciliation = db::query!(
            "UPDATE reconciliations
             SET status = 'cancelled',
                 cleared_balance = NULL,
                 uncleared_total = NULL,
                 cancelled_at = now(),
                 cancelled_by = {actor_user_id},
                 updated_at = now()
             WHERE id = {reconciliation_id} AND workspace_id = {workspace_id}
             RETURNING id, workspace_id, financial_account_id, statement_start_date, statement_end_date,
                       beginning_balance, statement_ending_balance, cleared_balance, uncleared_total,
                       status, completed_at, completed_by, reopened_at, reopened_by, cancelled_at, cancelled_by,
                       created_at, updated_at"
        )
        .update_returning_as()
        .await?
        .ok_or_else(|| laravel::Error::msg("Reconciliation not found"))?;

        Self::log_activity(
            workspace_id,
            actor_user_id,
            reconciliation_id,
            "reconciliation.cancelled",
            json!({
                "financial_account_id": cancelled.financial_account_id,
                "statement_start_date": cancelled.statement_start_date.to_string(),
                "statement_end_date": cancelled.statement_end_date.to_string(),
                "removed_matches": released,
            }),
        )
        .await?;
        Self::announce_update(&cancelled, "cancelled").await?;
        Ok(cancelled)
    }

    async fn fetch_reconciliation(workspace_id: Uuid, id: Uuid) -> laravel::Result<Reconciliation> {
        db::query!(
            "SELECT id, workspace_id, financial_account_id, statement_start_date, statement_end_date,
                    beginning_balance, statement_ending_balance, cleared_balance, uncleared_total,
                    status, completed_at, completed_by, reopened_at, reopened_by, cancelled_at, cancelled_by,
                    created_at, updated_at
             FROM reconciliations
             WHERE id = {id} AND workspace_id = {workspace_id}"
        )
        .select_one_as()
        .await?
        .ok_or_else(|| laravel::Error::msg("Reconciliation not found"))
    }

    // Canonical writers acquire the financial-account scope token before this row, then lock
    // workspace/envelope/child rows in the order documented in crate::lock_order.
    // Do not invert that order in callers.
    async fn fetch_reconciliation_for_update(workspace_id: Uuid, id: Uuid) -> laravel::Result<Reconciliation> {
        db::query!(
            "SELECT id, workspace_id, financial_account_id, statement_start_date, statement_end_date,
                    beginning_balance, statement_ending_balance, cleared_balance, uncleared_total,
                    status, completed_at, completed_by, reopened_at, reopened_by, cancelled_at, cancelled_by,
                    created_at, updated_at
             FROM reconciliations
             WHERE id = {id} AND workspace_id = {workspace_id}
             FOR UPDATE"
        )
        .select_one_as()
        .await?
        .ok_or_else(|| laravel::Error::msg("Reconciliation not found"))
    }

    async fn fetch_financial_account(workspace_id: Uuid, id: Uuid) -> laravel::Result<FinancialAccount> {
        db::query!(
            "SELECT id, workspace_id, account_id, name, institution_name, account_mask,
                    account_kind, currency_code, is_active, created_at, updated_at
             FROM financial_accounts
             WHERE id = {id} AND workspace_id = {workspace_id}"
        )
        .select_one_as()
        .await?
        .ok_or_else(|| laravel::Error::msg("Financial account not found"))
    }

    async fn fetch_linked_account_info(workspace_id: Uuid, account_id: Uuid) -> laravel::Result<LinkedAccountInfo> {
        db::query!(
            "SELECT account_number, name, account_type, normal_balance, is_active
             FROM accounts
             WHERE id = {account_id} AND workspace_id = {workspace_id}"
        )
        .select_one_as()
        .await?
        .ok_or_else(|| laravel::Error::msg("Linked ledger account not found"))
    }

    async fn fetch_workspace_functional_currency(workspace_id: Uuid) -> laravel::Result<String> {
        db::query!(
            "SELECT functional_currency
             FROM workspaces
             WHERE id = {workspace_id}"
        )
        .scalar::<String>()
        .await?
        .ok_or_else(|| laravel::Error::msg("Workspace not found"))
    }

    async fn compute_cleared_delta(
        workspace_id: Uuid,
        reconciliation_id: Uuid,
        fa: &FinancialAccount,
        normal_balance: &str,
        use_foreign: bool,
        finalizing: bool,
    ) -> laravel::Result<Decimal> {
        let rows: Vec<ClearedLineRow> = db::query!(
            "SELECT jl.account_id, jl.debit, jl.credit, jl.foreign_debit, jl.foreign_credit, jh.status
             FROM reconciliation_matches rm
             INNER JOIN statement_lines sl ON sl.id = rm.statement_line_id
             INNER JOIN journal_lines jl ON jl.id = rm.journal_line_id
             INNER JOIN journal_headers jh ON jh.id = jl.journal_header_id
             WHERE rm.workspace_id = {workspace_id}
               AND rm.reconciliation_id = {reconciliation_id}
               AND sl.is_ignored = FALSE"
        )
        .select_as()
        .await?;

        let mut total = Decimal::from(0);
        for row in rows {
            if row.account_id != fa.account_id {
                return Err(laravel::Error::msg(
                    "Reconciliation contains a match for a different ledger account than the financial account",
                ));
            }
            if row.status != "posted" {
                if !finalizing {
                    continue;
                }
                return Err(laravel::Error::msg(
                    "Reconciliation references a non-posted journal line; unmatch it before finalizing",
                ));
            }
            let ledger_amount = if use_foreign {
                signed_impact(normal_balance, row.foreign_debit, row.foreign_credit)
            } else {
                signed_impact(normal_balance, row.debit, row.credit)
            };
            total += round_to_minor_units(&ledger_amount, &fa.currency_code);
        }
        Ok(total)
    }

    /// What the lines that can still be matched come to.
    async fn compute_uncleared_total(
        workspace_id: Uuid,
        fa: &FinancialAccount,
        as_of: Date,
        normal_balance: &str,
        foreign_currency_filter: Option<&str>,
    ) -> laravel::Result<Decimal> {
        #[derive(db::FromRow)]
        struct DebitCreditRow {
            id: Uuid,
            debit: Decimal,
            credit: Decimal,
            foreign_debit: Decimal,
            foreign_credit: Decimal,
        }

        let account_id = fa.account_id;
        let left_out = Self::left_out_lines(workspace_id, fa.id).await?;
        let rows: Vec<DebitCreditRow> = if let Some(ccy) = foreign_currency_filter {
            db::query!(
                "SELECT jl.id, jl.debit, jl.credit, jl.foreign_debit, jl.foreign_credit
                 FROM journal_lines jl
                 INNER JOIN journal_headers jh ON jh.id = jl.journal_header_id
                 LEFT JOIN reconciliation_matches rm ON rm.journal_line_id = jl.id
                 WHERE jl.workspace_id = {workspace_id}
                   AND jl.account_id = {account_id}
                   AND jl.currency_code = {ccy}
                   AND jh.status = 'posted'
                   AND jh.entry_date <= {as_of}
                   AND rm.id IS NULL"
            )
            .select_as()
            .await?
        } else {
            db::query!(
                "SELECT jl.id, jl.debit, jl.credit, jl.foreign_debit, jl.foreign_credit
                 FROM journal_lines jl
                 INNER JOIN journal_headers jh ON jh.id = jl.journal_header_id
                 LEFT JOIN reconciliation_matches rm ON rm.journal_line_id = jl.id
                 WHERE jl.workspace_id = {workspace_id}
                   AND jl.account_id = {account_id}
                   AND jh.status = 'posted'
                   AND jh.entry_date <= {as_of}
                   AND rm.id IS NULL"
            )
            .select_as()
            .await?
        };

        let use_foreign = foreign_currency_filter.is_some();
        let mut total = Decimal::from(0);
        for row in rows.into_iter().filter(|row| !left_out.contains(&row.id)) {
            total += if use_foreign {
                signed_impact(normal_balance, row.foreign_debit, row.foreign_credit)
            } else {
                signed_impact(normal_balance, row.debit, row.credit)
            };
        }
        Ok(total)
    }

    pub async fn upsert_statement_page(
        workspace_id: Uuid,
        reconciliation_id: Uuid,
        page_index: i32,
        content_type: &str,
        image_data: Vec<u8>,
    ) -> laravel::Result<()> {
        assert_operational_write_allowed(workspace_id).await?;
        if page_index < 0 {
            return Err(laravel::Error::msg("Statement page_index must be >= 0"));
        }
        let id = str::uuid();
        db::query!(
            "INSERT INTO reconciliation_statement_pages (
                 id, workspace_id, reconciliation_id, page_index, content_type, image_data
             )
             VALUES ({id}, {workspace_id}, {reconciliation_id}, {page_index}, {content_type}, {image_data})
             ON CONFLICT (reconciliation_id, page_index) WHERE NOT kept_as_proof
             DO UPDATE SET
                 content_type = EXCLUDED.content_type,
                 image_data = EXCLUDED.image_data,
                 updated_at = now()"
        )
        .insert()
        .await?;
        Ok(())
    }

    pub async fn list_statement_pages(
        workspace_id: Uuid,
        reconciliation_id: Uuid,
    ) -> laravel::Result<Vec<StatementPageVersion>> {
        #[derive(db::FromRow)]
        struct PageVersionRow {
            page_index: i32,
            version: String,
        }
        let rows: Vec<PageVersionRow> = db::query!(
            "SELECT page_index,
                    id::text || '-' || (EXTRACT(EPOCH FROM updated_at) * 1000000)::bigint::text AS version
             FROM reconciliation_statement_pages
             WHERE workspace_id = {workspace_id}
               AND reconciliation_id = {reconciliation_id}
               AND NOT kept_as_proof
             ORDER BY page_index ASC"
        )
        .select_as()
        .await?;
        Ok(rows
            .into_iter()
            .map(|r| StatementPageVersion {
                page_index: r.page_index,
                version: r.version,
            })
            .collect())
    }

    pub async fn list_statement_page_indices(workspace_id: Uuid, reconciliation_id: Uuid) -> laravel::Result<Vec<i32>> {
        Ok(Self::list_statement_pages(workspace_id, reconciliation_id)
            .await?
            .into_iter()
            .map(|p| p.page_index)
            .collect())
    }

    pub async fn get_statement_page(
        workspace_id: Uuid,
        reconciliation_id: Uuid,
        page_index: i32,
    ) -> laravel::Result<Option<StatementPageImage>> {
        #[derive(db::FromRow)]
        struct PageDataRow {
            page_index: i32,
            content_type: String,
            image_data: Vec<u8>,
        }
        let row: Option<PageDataRow> = db::query!(
            "SELECT page_index, content_type, image_data
             FROM reconciliation_statement_pages
             WHERE workspace_id = {workspace_id}
               AND reconciliation_id = {reconciliation_id}
               AND page_index = {page_index}
               AND NOT kept_as_proof"
        )
        .select_one_as()
        .await?;
        Ok(row.map(|r| StatementPageImage {
            page_index: r.page_index,
            content_type: r.content_type,
            image_data: r.image_data,
        }))
    }

    /// The pages of removed or replaced statements that stay, because a line on them is still in the books.
    pub async fn list_proof_pages(workspace_id: Uuid, reconciliation_id: Uuid) -> laravel::Result<Vec<ProofPage>> {
        db::query!(
            "SELECT id, page_index FROM reconciliation_statement_pages
             WHERE workspace_id = {workspace_id}
               AND reconciliation_id = {reconciliation_id}
               AND kept_as_proof
             ORDER BY created_at, page_index"
        )
        .select_as()
        .await
    }

    pub async fn get_proof_page(
        workspace_id: Uuid,
        reconciliation_id: Uuid,
        page_id: Uuid,
    ) -> laravel::Result<Option<StatementPageImage>> {
        db::query!(
            "SELECT page_index, content_type, image_data FROM reconciliation_statement_pages
             WHERE workspace_id = {workspace_id}
               AND reconciliation_id = {reconciliation_id}
               AND id = {page_id}
               AND kept_as_proof"
        )
        .select_one_as()
        .await
    }

    pub async fn statement_document_version(
        workspace_id: Uuid,
        reconciliation_id: Uuid,
    ) -> laravel::Result<Option<String>> {
        let version: Option<String> = db::query!(
            "SELECT id::text || '-' || (EXTRACT(EPOCH FROM updated_at) * 1000000)::bigint::text
             FROM reconciliation_statement_documents
             WHERE workspace_id = {workspace_id}
               AND reconciliation_id = {reconciliation_id}
             LIMIT 1"
        )
        .scalar()
        .await?;
        Ok(version)
    }

    pub async fn has_statement_document(workspace_id: Uuid, reconciliation_id: Uuid) -> laravel::Result<bool> {
        Ok(Self::statement_document_version(workspace_id, reconciliation_id)
            .await?
            .is_some())
    }

    pub async fn get_statement_document(
        workspace_id: Uuid,
        reconciliation_id: Uuid,
    ) -> laravel::Result<Option<StatementDocumentRecord>> {
        #[derive(db::FromRow)]
        struct DocRow {
            id: Uuid,
            filename: String,
            content_type: String,
            file_size_bytes: i64,
            file_data: Vec<u8>,
        }
        let row: Option<DocRow> = db::query!(
            "SELECT id, filename, content_type, file_size_bytes, file_data
             FROM reconciliation_statement_documents
             WHERE workspace_id = {workspace_id}
               AND reconciliation_id = {reconciliation_id}"
        )
        .select_one_as()
        .await?;
        Ok(row.map(|r| StatementDocumentRecord {
            id: r.id,
            filename: r.filename,
            content_type: r.content_type,
            file_size_bytes: r.file_size_bytes,
            file_data: r.file_data,
        }))
    }

    pub async fn upsert_statement_document(
        workspace_id: Uuid,
        actor_user_id: i64,
        input: StatementDocumentInput,
    ) -> laravel::Result<StatementDocumentMeta> {
        assert_operational_write_allowed(workspace_id).await?;
        let StatementDocumentInput {
            reconciliation_id,
            filename,
            content_type,
            file_data,
            rendered_pages,
            preserved_extraction_id,
        } = input;
        let rec = Self::fetch_reconciliation_for_update(workspace_id, reconciliation_id).await?;
        if rec.status != "in_progress" {
            return Err(laravel::Error::msg(
                "Statement documents can only be uploaded or replaced on in-progress reconciliations",
            ));
        }
        PeriodCloseService::assert_date_open(workspace_id, rec.statement_end_date).await?;

        let file_size_bytes = file_data.len() as i64;
        if file_size_bytes <= 0 {
            return Err(laravel::Error::msg("Uploaded statement file cannot be empty"));
        }

        let file_sha256 = hex::encode(Sha256::digest(&file_data));
        let next_file = StatementEnd::ReplacedBy(&file_sha256);
        delete_statement_pictures(workspace_id, reconciliation_id, actor_user_id, next_file).await?;

        let doc_id = str::uuid();
        let saved_id: Uuid = db::query!(
            "INSERT INTO reconciliation_statement_documents (
                 id, workspace_id, reconciliation_id, filename, content_type,
                 file_size_bytes, file_data, uploaded_by
             )
             VALUES (
                 {doc_id}, {workspace_id}, {reconciliation_id}, {filename}, {content_type},
                 {file_size_bytes}, {file_data}, {actor_user_id}
             )
             ON CONFLICT (reconciliation_id)
             DO UPDATE SET
                 filename = EXCLUDED.filename,
                 content_type = EXCLUDED.content_type,
                 file_size_bytes = EXCLUDED.file_size_bytes,
                 file_data = EXCLUDED.file_data,
                 uploaded_by = EXCLUDED.uploaded_by,
                 updated_at = now()
             RETURNING id"
        )
        .scalar()
        .await?
        .ok_or_else(|| laravel::Error::msg("Failed to persist statement document"))?;

        Self::clear_places_on_statement(workspace_id, reconciliation_id, preserved_extraction_id).await?;

        let page_count = rendered_pages.len();
        for (idx, (page_ct, page_bytes)) in rendered_pages.into_iter().enumerate() {
            Self::upsert_statement_page(workspace_id, reconciliation_id, idx as i32, &page_ct, page_bytes).await?;
        }

        Self::log_activity(
            workspace_id,
            actor_user_id,
            reconciliation_id,
            if saved_id == doc_id {
                "reconciliation.document_uploaded"
            } else {
                "reconciliation.document_replaced"
            },
            json!({ "filename": filename, "page_count": page_count }),
        )
        .await?;
        Self::announce_update(&rec, "document_uploaded").await?;

        Ok(StatementDocumentMeta {
            id: saved_id,
            filename,
            content_type,
            file_size_bytes,
            page_count,
        })
    }

    /// A read that was linked while the caller waited for the reconciliation is not locked.
    async fn assert_reads_are_locked(
        workspace_id: Uuid,
        reconciliation_id: Uuid,
        locked_ids: &[Uuid],
    ) -> laravel::Result<()> {
        let linked_ids: Vec<Uuid> = db::query!(
            "SELECT id FROM statement_extractions
             WHERE workspace_id = {workspace_id}
               AND reconciliation_id = {reconciliation_id}"
        )
        .select_as()
        .await?;
        if linked_ids.iter().any(|id| !locked_ids.contains(id)) {
            return Err(laravel::Error::msg(
                "Someone else imported a statement here at the same moment. Try again.",
            ));
        }
        Ok(())
    }

    /// The lines no longer point to a place on the attached statement, apart from those of `kept_read` and those that were
    /// committed from the review list. A matched line without a read keeps its page number, which names its proof.
    async fn clear_places_on_statement(
        workspace_id: Uuid,
        reconciliation_id: Uuid,
        kept_read: Option<Uuid>,
    ) -> laravel::Result<()> {
        db::query!(
            "UPDATE statement_lines line
             SET bbox = NULL,
                 page = CASE WHEN line.extraction_id IS NULL AND EXISTS (
                     SELECT 1 FROM reconciliation_matches match
                     WHERE match.workspace_id = line.workspace_id AND match.statement_line_id = line.id
                 ) THEN line.page END,
                 updated_at = now()
             WHERE line.workspace_id = {workspace_id}
               AND line.reconciliation_id = {reconciliation_id}
               AND (line.bbox IS NOT NULL OR line.page IS NOT NULL)
               AND ({kept_read}::uuid IS NULL OR line.extraction_id IS DISTINCT FROM {kept_read})
               AND NOT EXISTS (
                   SELECT 1
                     FROM ingestion_items committed_item
                    WHERE committed_item.workspace_id = line.workspace_id
                      AND committed_item.committed_statement_line_id = line.id
                      AND committed_item.commit_state = 'statement_line_committed'
               )"
        )
        .update()
        .await?;
        Ok(())
    }

    /// Takes the attached statement away, with its stored pictures. A page stays as proof while a line on it is in the
    /// books.
    pub async fn remove_statement_document(
        workspace_id: Uuid,
        actor_user_id: i64,
        reconciliation_id: Uuid,
        clear_lines: bool,
    ) -> laravel::Result<u64> {
        assert_operational_write_allowed(workspace_id).await?;
        let extraction_ids = lock_statement_reads(workspace_id, reconciliation_id).await?;
        let rec = Self::fetch_reconciliation_for_update(workspace_id, reconciliation_id).await?;
        if rec.status != "in_progress" {
            return Err(laravel::Error::msg(
                "Statement documents can only be removed on in-progress reconciliations",
            ));
        }
        Self::assert_reads_are_locked(workspace_id, reconciliation_id, &extraction_ids).await?;
        PeriodCloseService::assert_date_open(workspace_id, rec.statement_end_date).await?;

        if clear_lines {
            let committed_clear_candidates: i64 = db::query!(
                "SELECT COUNT(*)::bigint
                 FROM ingestion_items committed_item
                 JOIN statement_lines line
                   ON line.workspace_id = committed_item.workspace_id
                  AND line.id = committed_item.committed_statement_line_id
                 WHERE committed_item.workspace_id = {workspace_id}
                   AND committed_item.commit_state = 'statement_line_committed'
                   AND line.reconciliation_id = {reconciliation_id}
                   AND line.is_ignored = FALSE
                   AND line.id NOT IN (
                       SELECT statement_line_id
                       FROM reconciliation_matches
                       WHERE workspace_id = {workspace_id}
                         AND reconciliation_id = {reconciliation_id}
                   )"
            )
            .scalar()
            .await?
            .unwrap_or(0);
            if committed_clear_candidates > 0 {
                return Err(laravel::Error::msg(
                    "Committed staged statement lines cannot be removed by clearing the statement document",
                ));
            }

            let earliest_candidate: Option<Date> = db::query!(
                "SELECT transaction_date
                 FROM statement_lines
                 WHERE workspace_id = {workspace_id}
                   AND reconciliation_id = {reconciliation_id}
                   AND is_ignored = FALSE
                   AND id NOT IN (
                       SELECT statement_line_id
                       FROM reconciliation_matches
                       WHERE workspace_id = {workspace_id}
                         AND reconciliation_id = {reconciliation_id}
                   )
                 ORDER BY transaction_date ASC
                 LIMIT 1"
            )
            .scalar()
            .await?;

            if let Some(min_date) = earliest_candidate {
                PeriodCloseService::assert_date_open(workspace_id, min_date).await?;
            }
        }

        delete_statement_pictures(workspace_id, reconciliation_id, actor_user_id, StatementEnd::Removed).await?;
        let removed_filename: Option<String> = db::query!(
            "DELETE FROM reconciliation_statement_documents
             WHERE workspace_id = {workspace_id}
               AND reconciliation_id = {reconciliation_id}
             RETURNING filename"
        )
        .delete_returning_as()
        .await?;

        let cleared_lines = if clear_lines {
            db::query!(
                "DELETE FROM statement_lines
                 WHERE workspace_id = {workspace_id}
                   AND reconciliation_id = {reconciliation_id}
                   AND is_ignored = FALSE
                   AND id NOT IN (
                       SELECT statement_line_id
                       FROM reconciliation_matches
                       WHERE workspace_id = {workspace_id}
                         AND reconciliation_id = {reconciliation_id}
                   )"
            )
            .delete()
            .await?
        } else {
            0
        };

        Self::clear_places_on_statement(workspace_id, reconciliation_id, None).await?;

        // A reading with no lines left here can be committed again, to any account.
        for extraction_id in extraction_ids {
            db::query!(
                "UPDATE statement_extractions
                 SET reconciliation_id = NULL, updated_at = now()
                 WHERE workspace_id = {workspace_id}
                   AND id = {extraction_id}
                   AND NOT EXISTS (
                       SELECT 1
                         FROM statement_lines
                        WHERE workspace_id = {workspace_id}
                          AND extraction_id = {extraction_id}
                   )"
            )
            .update()
            .await?;
        }

        if removed_filename.is_some() || cleared_lines > 0 {
            Self::log_activity(
                workspace_id,
                actor_user_id,
                reconciliation_id,
                "reconciliation.document_removed",
                json!({ "filename": removed_filename, "cleared_lines": cleared_lines }),
            )
            .await?;
        }
        Self::announce_update(&rec, "document_removed").await?;

        Ok(cleared_lines)
    }

    pub async fn reconfigure(
        workspace_id: Uuid,
        actor_user_id: i64,
        reconciliation_id: Uuid,
        input: ReconfigureReconciliationInput,
    ) -> laravel::Result<Reconciliation> {
        assert_operational_write_allowed(workspace_id).await?;
        let rec = Self::fetch_reconciliation_for_update(workspace_id, reconciliation_id).await?;
        if rec.status != "in_progress" {
            return Err(laravel::Error::msg(
                "Only in-progress reconciliations can be reconfigured",
            ));
        }

        PeriodCloseService::assert_date_open(workspace_id, rec.statement_end_date).await?;

        let new_start = input.statement_start_date.unwrap_or(rec.statement_start_date);
        let new_end = input.statement_end_date.unwrap_or(rec.statement_end_date);
        if new_start > new_end {
            return Err(laravel::Error::msg(
                "statement_start_date cannot be after statement_end_date",
            ));
        }

        PeriodCloseService::assert_date_open(workspace_id, new_start).await?;
        PeriodCloseService::assert_date_open(workspace_id, new_end).await?;

        Self::lock_matched_entries(workspace_id, reconciliation_id, None, &[]).await?;
        let later_matches: i64 = db::query!(
            "SELECT COUNT(*)::bigint
             FROM reconciliation_matches rm
             JOIN journal_lines jl ON jl.id = rm.journal_line_id
             JOIN journal_headers jh ON jh.id = jl.journal_header_id
             WHERE rm.workspace_id = {workspace_id}
               AND rm.reconciliation_id = {reconciliation_id}
               AND jh.entry_date > {new_end}"
        )
        .scalar()
        .await?
        .unwrap_or(0);
        if later_matches > 0 {
            return Err(laravel::Error::msg(
                "Cannot move statement_end_date before an already-matched ledger entry; unmatch later entries first",
            ));
        }

        let new_beginning = match input.beginning_balance {
            Some(Some(val)) => val,
            Some(None) => {
                let fa_id = rec.financial_account_id;
                Self::previous_closing_balance(workspace_id, fa_id, new_start, Some(reconciliation_id))
                    .await?
                    .unwrap_or_else(|| Decimal::from(0))
            }
            None => rec.beginning_balance.clone(),
        };
        let new_ending = input
            .statement_ending_balance
            .unwrap_or_else(|| rec.statement_ending_balance.clone());

        let updated: Reconciliation = db::query!(
            "UPDATE reconciliations
             SET statement_start_date = {new_start},
                 statement_end_date = {new_end},
                 beginning_balance = {new_beginning},
                 statement_ending_balance = {new_ending},
                 updated_at = now()
             WHERE id = {reconciliation_id} AND workspace_id = {workspace_id}
             RETURNING id, workspace_id, financial_account_id, statement_start_date, statement_end_date,
                       beginning_balance, statement_ending_balance, cleared_balance, uncleared_total,
                       status, completed_at, completed_by, reopened_at, reopened_by, cancelled_at, cancelled_by,
                       created_at, updated_at"
        )
        .update_returning_as()
        .await?
        .ok_or_else(|| laravel::Error::msg("Reconciliation not found"))?;

        let log_id = str::uuid();
        let meta = json!({
            "statement_start_date": updated.statement_start_date.to_string(),
            "statement_end_date": updated.statement_end_date.to_string(),
            "beginning_balance": updated.beginning_balance.to_string(),
            "statement_ending_balance": updated.statement_ending_balance.to_string(),
        });
        db::query!(
            "INSERT INTO activity_logs (id, workspace_id, actor_user_id, action, entity_type, entity_id, metadata)
             VALUES ({log_id}, {workspace_id}, {actor_user_id}, 'reconciliation.reconfigured', 'reconciliation', {reconciliation_id}, {meta})"
        )
        .insert()
        .await?;
        Self::announce_update(&updated, "reconfigured").await?;

        Ok(updated)
    }

    pub async fn list_comments(
        workspace_id: Uuid,
        reconciliation_id: Uuid,
    ) -> laravel::Result<Vec<ReconciliationCommentView>> {
        let exists: i64 = db::query!(
            "SELECT COUNT(*)::bigint FROM reconciliations
             WHERE id = {reconciliation_id} AND workspace_id = {workspace_id}"
        )
        .scalar()
        .await?
        .unwrap_or(0);
        if exists == 0 {
            return Err(laravel::Error::msg("Reconciliation not found"));
        }

        #[derive(db::FromRow)]
        struct CommentRow {
            id: Uuid,
            reconciliation_id: Uuid,
            user_id: i64,
            user_name: String,
            user_email: String,
            body: String,
            statement_line_id: Option<Uuid>,
            created_at: String,
            updated_at: String,
        }

        let rows: Vec<CommentRow> = db::query!(
            "SELECT c.id, c.reconciliation_id, c.user_id,
                    u.name AS user_name, u.email AS user_email,
                    c.body, c.statement_line_id,
                    to_char(c.created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"') AS created_at,
                    to_char(c.updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"') AS updated_at
             FROM reconciliation_comments c
             JOIN users u ON u.id = c.user_id
             WHERE c.workspace_id = {workspace_id}
               AND c.reconciliation_id = {reconciliation_id}
             ORDER BY c.created_at ASC, c.id ASC"
        )
        .select_as()
        .await?;

        Ok(rows
            .into_iter()
            .map(|r| ReconciliationCommentView {
                id: r.id,
                reconciliation_id: r.reconciliation_id,
                user_id: r.user_id,
                user_name: r.user_name,
                user_email: r.user_email,
                body: r.body,
                statement_line_id: r.statement_line_id,
                created_at: r.created_at,
                updated_at: r.updated_at,
            })
            .collect())
    }

    fn assert_takes_notes(rec: &Reconciliation) -> laravel::Result<()> {
        if rec.status == "cancelled" {
            return Err(laravel::Error::msg(
                "This reconciliation is cancelled and can only be read",
            ));
        }
        Ok(())
    }

    pub async fn add_comment(
        workspace_id: Uuid,
        reconciliation_id: Uuid,
        actor_user_id: i64,
        body: &str,
        statement_line_id: Option<Uuid>,
    ) -> laravel::Result<ReconciliationCommentView> {
        assert_operational_write_allowed(workspace_id).await?;
        let trimmed = body.trim();
        if trimmed.is_empty() {
            return Err(laravel::Error::msg("Comment body cannot be empty"));
        }
        if trimmed.chars().count() > 4000 {
            return Err(laravel::Error::msg("Comment body cannot exceed 4000 characters"));
        }

        let rec = Self::fetch_reconciliation(workspace_id, reconciliation_id).await?;
        Self::assert_takes_notes(&rec)?;

        if let Some(sl_id) = statement_line_id {
            let line_exists: i64 = db::query!(
                "SELECT COUNT(*)::bigint FROM statement_lines
                 WHERE id = {sl_id}
                   AND workspace_id = {workspace_id}
                   AND reconciliation_id = {reconciliation_id}"
            )
            .scalar()
            .await?
            .unwrap_or(0);
            if line_exists == 0 {
                return Err(laravel::Error::msg(
                    "statement_line_id does not belong to this reconciliation",
                ));
            }
        }

        let id = str::uuid();
        db::query!(
            "INSERT INTO reconciliation_comments (
                 id, workspace_id, reconciliation_id, statement_line_id, user_id, body
             )
             VALUES ({id}, {workspace_id}, {reconciliation_id}, {statement_line_id}, {actor_user_id}, {trimmed})"
        )
        .insert()
        .await?;

        #[derive(db::FromRow)]
        struct CommentRow {
            id: Uuid,
            reconciliation_id: Uuid,
            user_id: i64,
            user_name: String,
            user_email: String,
            body: String,
            statement_line_id: Option<Uuid>,
            created_at: String,
            updated_at: String,
        }

        let row: CommentRow = db::query!(
            "SELECT c.id, c.reconciliation_id, c.user_id,
                    u.name AS user_name, u.email AS user_email,
                    c.body, c.statement_line_id,
                    to_char(c.created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"') AS created_at,
                    to_char(c.updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"') AS updated_at
             FROM reconciliation_comments c
             JOIN users u ON u.id = c.user_id
             WHERE c.id = {id} AND c.workspace_id = {workspace_id}"
        )
        .select_one_as()
        .await?
        .ok_or_else(|| laravel::Error::msg("Inserted comment not found"))?;

        Self::announce_update(&rec, "comment_added").await?;

        Ok(ReconciliationCommentView {
            id: row.id,
            reconciliation_id: row.reconciliation_id,
            user_id: row.user_id,
            user_name: row.user_name,
            user_email: row.user_email,
            body: row.body,
            statement_line_id: row.statement_line_id,
            created_at: row.created_at,
            updated_at: row.updated_at,
        })
    }

    pub async fn delete_comment(
        workspace_id: Uuid,
        reconciliation_id: Uuid,
        comment_id: Uuid,
        actor_user_id: i64,
        can_delete_any: bool,
    ) -> laravel::Result<bool> {
        assert_operational_write_allowed(workspace_id).await?;
        let author_id: Option<i64> = db::query!(
            "SELECT user_id FROM reconciliation_comments
             WHERE id = {comment_id}
               AND workspace_id = {workspace_id}
               AND reconciliation_id = {reconciliation_id}"
        )
        .scalar()
        .await?;

        let Some(author_id) = author_id else {
            return Ok(false);
        };

        if author_id != actor_user_id && !can_delete_any {
            return Err(laravel::Error::msg(
                "Only the comment author or workspace owner/admin can delete this comment",
            ));
        }
        let rec = Self::fetch_reconciliation(workspace_id, reconciliation_id).await?;
        Self::assert_takes_notes(&rec)?;

        let deleted = db::query!(
            "DELETE FROM reconciliation_comments
             WHERE id = {comment_id}
               AND workspace_id = {workspace_id}
               AND reconciliation_id = {reconciliation_id}"
        )
        .delete()
        .await?;

        if deleted > 0 {
            Self::announce_update(&rec, "comment_deleted").await?;
        }

        Ok(deleted > 0)
    }

    pub async fn load_prior_match_history(
        workspace_id: Uuid,
        reconciliation_id: Uuid,
    ) -> laravel::Result<crate::accounting::reconciliation_smart::PriorMatchHistory> {
        #[derive(db::FromRow)]
        struct PriorRow {
            party_name: String,
            stmt_desc: String,
        }
        let rows: Vec<PriorRow> = db::query!(
            "SELECT DISTINCT lower(trim(COALESCE(p.name, ''))) AS party_name,
                             lower(trim(sl.description)) AS stmt_desc
             FROM reconciliation_matches rm
             JOIN reconciliations r ON r.id = rm.reconciliation_id
             JOIN statement_lines sl ON sl.id = rm.statement_line_id
             JOIN journal_lines jl ON jl.id = rm.journal_line_id
             JOIN journal_headers jh ON jh.id = jl.journal_header_id
             LEFT JOIN parties p ON p.id = COALESCE(jl.party_id, jh.party_id)
             WHERE rm.workspace_id = {workspace_id}
               AND r.status = 'completed'
               AND r.id <> {reconciliation_id}"
        )
        .select_as()
        .await?;

        let mut history = crate::accounting::reconciliation_smart::PriorMatchHistory::default();
        for row in rows {
            let norm_desc = normalize_text(&row.stmt_desc);
            let norm_party = normalize_text(&row.party_name);
            if !norm_desc.is_empty() {
                if !norm_party.is_empty() {
                    history.party_stmt_pairs.insert((norm_party, norm_desc));
                } else {
                    history.stmt_descriptions.insert(norm_desc);
                }
            }
        }
        Ok(history)
    }

    pub async fn load_reconciliation_index_stats(
        workspace_id: Uuid,
    ) -> laravel::Result<std::collections::HashMap<Uuid, ReconciliationIndexStats>> {
        #[derive(db::FromRow)]
        struct StatsRow {
            reconciliation_id: Uuid,
            statement_line_count: i64,
            matched_line_count: i64,
            unmatched_line_count: i64,
            has_statement_document: bool,
        }

        let rows: Vec<StatsRow> = db::query!(
            "SELECT r.id AS reconciliation_id,
                    (SELECT COUNT(*)::bigint
                     FROM statement_lines sl
                     WHERE sl.workspace_id = {workspace_id}
                       AND sl.reconciliation_id = r.id) AS statement_line_count,
                    (SELECT COUNT(DISTINCT rm.statement_line_id)::bigint
                     FROM reconciliation_matches rm
                     WHERE rm.workspace_id = {workspace_id}
                       AND rm.reconciliation_id = r.id) AS matched_line_count,
                    (SELECT COUNT(*)::bigint
                     FROM statement_lines sl
                     WHERE sl.workspace_id = {workspace_id}
                       AND sl.reconciliation_id = r.id
                       AND sl.is_ignored = FALSE
                       AND sl.id NOT IN (
                           SELECT rm.statement_line_id
                           FROM reconciliation_matches rm
                           WHERE rm.workspace_id = {workspace_id}
                             AND rm.reconciliation_id = r.id
                       )) AS unmatched_line_count,
                    (EXISTS (
                        SELECT 1 FROM reconciliation_statement_documents d
                        WHERE d.workspace_id = {workspace_id}
                          AND d.reconciliation_id = r.id
                    ) OR EXISTS (
                        SELECT 1 FROM reconciliation_statement_pages p
                        WHERE p.workspace_id = {workspace_id}
                          AND p.reconciliation_id = r.id
                          AND NOT p.kept_as_proof
                    )) AS has_statement_document
             FROM reconciliations r
             WHERE r.workspace_id = {workspace_id}"
        )
        .select_as()
        .await?;

        let mut map = std::collections::HashMap::with_capacity(rows.len());
        for row in rows {
            map.insert(
                row.reconciliation_id,
                ReconciliationIndexStats {
                    statement_line_count: row.statement_line_count as usize,
                    matched_line_count: row.matched_line_count as usize,
                    unmatched_line_count: row.unmatched_line_count as usize,
                    has_statement_document: row.has_statement_document,
                },
            );
        }
        Ok(map)
    }

    /// The reconciliation with exactly this period, or else the latest one that shares more than a
    /// boundary day with it.
    pub async fn find_reconciliation_for_period(
        workspace_id: Uuid,
        financial_account_id: Uuid,
        start_date: Date,
        end_date: Date,
    ) -> laravel::Result<Option<Reconciliation>> {
        let rows: Vec<Reconciliation> = db::query!(
            "SELECT * FROM reconciliations
             WHERE workspace_id = {workspace_id}
               AND financial_account_id = {financial_account_id}
               AND status <> 'cancelled'
               AND (
                   (statement_start_date = {start_date} AND statement_end_date = {end_date})
                   OR (statement_start_date < {end_date} AND statement_end_date > {start_date})
               )
             ORDER BY (statement_start_date = {start_date} AND statement_end_date = {end_date}) DESC,
                      statement_end_date DESC
             LIMIT 1"
        )
        .select_as()
        .await?;
        Ok(rows.into_iter().next())
    }

    pub async fn auto_match(
        workspace_id: Uuid,
        actor_user_id: i64,
        reconciliation_id: Uuid,
        explicit_pairs: Option<Vec<(Uuid, Uuid)>>,
        min_confidence: &str,
        ledger_lines: &[crate::accounting::reconciliation_smart::LedgerCandidate],
    ) -> laravel::Result<AutoMatchResult> {
        assert_operational_write_allowed(workspace_id).await?;
        let locked: Option<Uuid> = db::query!(
            "SELECT id FROM reconciliations
             WHERE id = {reconciliation_id} AND workspace_id = {workspace_id}
             FOR UPDATE"
        )
        .scalar()
        .await?;
        if locked.is_none() {
            return Err(laravel::Error::msg("Reconciliation not found"));
        }

        let detail = Self::get_detail(workspace_id, reconciliation_id).await?;
        if detail.reconciliation.status != "in_progress" {
            return Err(laravel::Error::msg(
                "Auto-match can only be run on in-progress reconciliations",
            ));
        }
        PeriodCloseService::assert_date_open(workspace_id, detail.reconciliation.statement_end_date).await?;

        let matched_stmt_ids: HashSet<Uuid> = detail.matches.iter().map(|m| m.statement_line_id).collect();
        let matched_journal_ids: HashSet<Uuid> = detail.matches.iter().map(|m| m.journal_line_id).collect();
        let ignored_stmt_ids: HashSet<Uuid> = detail
            .statement_lines
            .iter()
            .filter(|sl| sl.is_ignored)
            .map(|sl| sl.id)
            .collect();

        let (source, target_pairs): (MatchSource, Vec<(Uuid, Uuid)>) = if let Some(pairs) = explicit_pairs
            && !pairs.is_empty()
        {
            (MatchSource::Person, pairs)
        } else {
            let history = Self::load_prior_match_history(workspace_id, reconciliation_id).await?;
            let financial_account =
                Self::fetch_financial_account(workspace_id, detail.reconciliation.financial_account_id).await?;
            let suggestions = crate::accounting::reconciliation_smart::compute_match_suggestions(
                &financial_account.currency_code,
                &detail.statement_lines,
                ledger_lines,
                &matched_stmt_ids,
                &matched_journal_ids,
                &history,
            );
            let pairs = suggestions
                .into_iter()
                .filter(|s| !s.tied)
                .filter(|s| match min_confidence {
                    "high" => s.confidence == "high",
                    _ => s.exact_match,
                })
                .map(|s| (s.statement_line_id, s.journal_line_id))
                .collect();
            (MatchSource::Automatic, pairs)
        };

        let target_line_ids: Vec<Uuid> = target_pairs.iter().map(|(_, journal_id)| *journal_id).collect();
        Self::lock_entries(workspace_id, &target_line_ids).await?;

        let mut created_matches = Vec::new();
        let mut skipped_count = 0usize;
        let mut used_stmt = matched_stmt_ids;
        let mut used_journal = matched_journal_ids;

        for (stmt_id, journal_id) in target_pairs {
            if ignored_stmt_ids.contains(&stmt_id) || used_stmt.contains(&stmt_id) || used_journal.contains(&journal_id)
            {
                skipped_count += 1;
                continue;
            }
            let (_, created) = Self::apply_match(
                workspace_id,
                actor_user_id,
                reconciliation_id,
                stmt_id,
                vec![journal_id],
                source,
            )
            .await?;
            used_stmt.insert(stmt_id);
            used_journal.insert(journal_id);
            created_matches.extend(created);
        }

        if !created_matches.is_empty() {
            Self::log_activity(
                workspace_id,
                actor_user_id,
                reconciliation_id,
                "reconciliation.auto_matched",
                json!({ "matched_count": created_matches.len(), "skipped_count": skipped_count }),
            )
            .await?;
        }

        Ok(AutoMatchResult {
            matched_count: created_matches.len(),
            skipped_count,
            matches: created_matches,
        })
    }
}
