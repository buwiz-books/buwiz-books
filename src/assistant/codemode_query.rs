use std::collections::BTreeSet;

use laravel::db;
use laravel::numeric::Decimal;
use laravel::str::Uuid;
use laravel::time::civil::Date;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::periods::Range;
use crate::accounting::normal_balance_for_type;
use crate::models::WorkspaceRole;
use crate::tenancy::{with_assistant_readonly_context, with_workspace_context};

pub const CODEMODE_QUERY_OP: &str = "codemode.query";
pub const MAX_QUERY_ROWS: u16 = 200;
pub const DEFAULT_QUERY_ROWS: u16 = 50;
pub const MAX_GROUP_DIMENSIONS: usize = 2;
pub const MAX_FILTER_IDS: usize = 25;
pub const MAX_FILTER_NAMES: i64 = 5;
pub const MAX_SOURCE_REFS: i64 = 10;
pub const MAX_RESPONSE_BYTES: usize = 32_768;
const ENVELOPE_HEADROOM_BYTES: usize = 512;
pub const DEFAULT_TIMEOUT_MS: u32 = 3_000;

const SENSITIVE_KEY_FRAGMENTS: &[&str] = &[
    "password",
    "secret",
    "token",
    "api_key",
    "ciphertext",
    "nonce",
    "otp",
    "credential",
    "private_key",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Dataset {
    PostedLedgerLines,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Measure {
    NetIncome,
    BalanceChange,
    NetActivity,
    TotalDebit,
    TotalCredit,
    LineCount,
    JournalCount,
}

impl Measure {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NetIncome => "net_income",
            Self::BalanceChange => "balance_change",
            Self::NetActivity => "net_activity",
            Self::TotalDebit => "total_debit",
            Self::TotalCredit => "total_credit",
            Self::LineCount => "line_count",
            Self::JournalCount => "journal_count",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::NetIncome => "Net income (income − expenses)",
            Self::BalanceChange => "Change in balance",
            Self::NetActivity => "Net activity (debit − credit)",
            Self::TotalDebit => "Total debits",
            Self::TotalCredit => "Total credits",
            Self::LineCount => "Ledger line count",
            Self::JournalCount => "Distinct journal count",
        }
    }

    pub fn is_monetary(self) -> bool {
        !matches!(self, Self::LineCount | Self::JournalCount)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GroupDimension {
    Account,
    AccountType,
    Dimension,
    Location,
    Month,
    TransactionType,
    Currency,
}

impl GroupDimension {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Account => "account",
            Self::AccountType => "account_type",
            Self::Dimension => "dimension",
            Self::Location => "location",
            Self::Month => "month",
            Self::TransactionType => "transaction_type",
            Self::Currency => "currency",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccountTypeFilter {
    Asset,
    Liability,
    Equity,
    Revenue,
    Expense,
    CostOfRevenue,
    OtherIncome,
    OtherExpense,
}

impl AccountTypeFilter {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Asset => "asset",
            Self::Liability => "liability",
            Self::Equity => "equity",
            Self::Revenue => "revenue",
            Self::Expense => "expense",
            Self::CostOfRevenue => "cost_of_revenue",
            Self::OtherIncome => "other_income",
            Self::OtherExpense => "other_expense",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransactionTypeFilter {
    PayIn,
    PayOut,
    Transfer,
    Journal,
}

impl TransactionTypeFilter {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::PayIn => "pay_in",
            Self::PayOut => "pay_out",
            Self::Transfer => "transfer",
            Self::Journal => "journal",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CurrencyMode {
    #[default]
    Functional,
    Original,
}

impl CurrencyMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Functional => "functional",
            Self::Original => "original",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OrderBy {
    #[default]
    MeasureDesc,
    MeasureAsc,
    GroupAsc,
    GroupDesc,
}

impl OrderBy {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::MeasureDesc => "measure_desc",
            Self::MeasureAsc => "measure_asc",
            Self::GroupAsc => "group_asc",
            Self::GroupDesc => "group_desc",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QueryFilters {
    #[serde(default)]
    pub account_types: Vec<AccountTypeFilter>,
    #[serde(default)]
    pub account_ids: Vec<Uuid>,
    #[serde(default)]
    pub dimension_ids: Vec<Uuid>,
    #[serde(default)]
    pub transaction_types: Vec<TransactionTypeFilter>,
    #[serde(default)]
    pub exclude_reversals: bool,
}

fn default_limit() -> u16 {
    DEFAULT_QUERY_ROWS
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QueryPlan {
    pub dataset: Dataset,
    pub measure: Measure,
    #[serde(default)]
    pub group_by: Vec<GroupDimension>,
    #[serde(default)]
    pub filters: QueryFilters,
    #[serde(default)]
    pub currency_mode: CurrencyMode,
    #[serde(default)]
    pub order_by: OrderBy,
    #[serde(default = "default_limit")]
    pub limit: u16,
}

impl QueryPlan {
    pub fn validate(&self) -> laravel::Result<()> {
        if self.group_by.len() > MAX_GROUP_DIMENSIONS {
            laravel::abort!(422, "At most two group_by dimensions are supported");
        }
        let mut seen = BTreeSet::new();
        for dim in &self.group_by {
            if !seen.insert(*dim) {
                laravel::abort!(422, "Duplicate group_by dimension");
            }
        }
        if self.filters.account_ids.len() > MAX_FILTER_IDS || self.filters.dimension_ids.len() > MAX_FILTER_IDS {
            laravel::abort!(422, "Too many filter IDs");
        }
        if self.limit == 0 || self.limit > MAX_QUERY_ROWS {
            laravel::abort!(422, "Query row limit must be between 1 and 200");
        }
        if self.currency_mode == CurrencyMode::Original && !self.group_by.contains(&GroupDimension::Currency) {
            laravel::abort!(
                422,
                "Original-currency queries must group by currency to avoid mixing unlike currencies in row totals"
            );
        }
        let one_balance_per_row =
            self.group_by.contains(&GroupDimension::Account) || self.group_by.contains(&GroupDimension::AccountType);
        if self.measure == Measure::BalanceChange && !one_balance_per_row {
            let sides = self
                .filters
                .account_types
                .iter()
                .map(|account_type| normal_balance_for_type(account_type.as_str()))
                .collect::<laravel::Result<BTreeSet<_>>>()?;
            if sides.len() != 1 {
                laravel::abort!(
                    422,
                    "A change in balance must be grouped by account or account type, or limited to account types that increase on the same side"
                );
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct QueryRowDto {
    pub group_keys: Vec<String>,
    pub group_labels: Vec<String>,
    pub measure_value: String,
    pub total_debit: String,
    pub total_credit: String,
    pub net_activity: String,
    pub line_count: i64,
    pub journal_count: i64,
}

#[derive(Clone, Debug, Serialize)]
pub struct SourceRefDto {
    pub id: Uuid,
    pub entry_number: String,
    pub entry_date: Date,
    pub href: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct QueryResultDto {
    pub kind: &'static str,
    pub operation: &'static str,
    pub exploratory: bool,
    pub dataset: &'static str,
    pub measure: &'static str,
    pub measure_label: &'static str,
    pub group_by: Vec<&'static str>,
    pub currency_mode: &'static str,
    pub functional_currency: String,
    pub period_label: String,
    pub from: Date,
    pub to: Date,
    pub status_scope: &'static str,
    pub account_types: Vec<&'static str>,
    pub transaction_types: Vec<&'static str>,
    pub account_filter_count: usize,
    pub account_names: Vec<String>,
    pub dimension_filter_count: usize,
    pub dimension_names: Vec<String>,
    pub exclude_reversals: bool,
    pub as_of: String,
    pub duration_ms: u64,
    pub rows: Vec<QueryRowDto>,
    pub returned_rows: usize,
    pub rows_truncated: bool,
    pub bytes_truncated: bool,
    pub total_matching_lines: i64,
    pub total_matching_journals: i64,
    pub scope_net_activity: Option<String>,
    pub scope_total_debit: Option<String>,
    pub scope_total_credit: Option<String>,
    pub source_refs: Vec<SourceRefDto>,
}

#[derive(Deserialize)]
struct RawGroupedRow {
    g1_key: Option<String>,
    g1_label: Option<String>,
    g2_key: Option<String>,
    g2_label: Option<String>,
    total_debit: Decimal,
    total_credit: Decimal,
    net_activity: Decimal,
    balance_change: Decimal,
    line_count: i64,
    journal_count: i64,
}

#[derive(Deserialize)]
struct RawScopeTotals {
    total_debit: Decimal,
    total_credit: Decimal,
    net_activity: Decimal,
    line_count: i64,
    journal_count: i64,
}

#[derive(Deserialize)]
struct RawSourceRef {
    journal_header_id: Uuid,
    entry_number: String,
    entry_date: Date,
}

#[derive(Deserialize)]
struct RawSnapshot {
    rows: Vec<RawGroupedRow>,
    totals: RawScopeTotals,
    refs: Vec<RawSourceRef>,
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

/// The items without repeats, in the order they were given.
fn distinct<T: PartialEq>(items: impl IntoIterator<Item = T>) -> Vec<T> {
    let mut kept = Vec::new();
    for item in items {
        if !kept.contains(&item) {
            kept.push(item);
        }
    }
    kept
}

fn join_csv<T: AsRef<str>>(items: &[T]) -> Option<String> {
    if items.is_empty() {
        None
    } else {
        Some(items.iter().map(AsRef::as_ref).collect::<Vec<_>>().join(","))
    }
}

fn join_uuids(ids: &[Uuid]) -> Option<String> {
    if ids.is_empty() {
        None
    } else {
        Some(ids.iter().map(Uuid::to_string).collect::<Vec<_>>().join(","))
    }
}

/// The names of the first chosen accounts and dimensions that the workspace has, in the order they were chosen.
/// The read-only role of the query sees only posted lines, so the names are read as the workspace member.
async fn filter_names(
    workspace_id: Uuid,
    actor_id: i64,
    role: WorkspaceRole,
    filters: &QueryFilters,
) -> laravel::Result<(Vec<String>, Vec<String>)> {
    if filters.account_ids.is_empty() && filters.dimension_ids.is_empty() {
        return Ok((Vec::new(), Vec::new()));
    }
    let account_ids = join_uuids(&filters.account_ids);
    let dimension_ids = join_uuids(&filters.dimension_ids);
    with_workspace_context(workspace_id, Some(actor_id), role, async move |_| {
        super::limit_reads_in_context().await?;
        let accounts = db::query!(
            "SELECT left(name, 160) FROM accounts
             WHERE workspace_id = {workspace_id} AND id = ANY(string_to_array({account_ids}, ',')::uuid[])
             ORDER BY array_position(string_to_array({account_ids}, ',')::uuid[], id)
             LIMIT {MAX_FILTER_NAMES}"
        )
        .select_as()
        .await?;
        let dimensions = db::query!(
            "SELECT left(name, 160) FROM dimensions
             WHERE workspace_id = {workspace_id} AND id = ANY(string_to_array({dimension_ids}, ',')::uuid[])
             ORDER BY array_position(string_to_array({dimension_ids}, ',')::uuid[], id)
             LIMIT {MAX_FILTER_NAMES}"
        )
        .select_as()
        .await?;
        Ok((accounts, dimensions))
    })
    .await
}

/// Fail-closed recursive key check ensuring no sensitive field names ever enter serialized output.
pub fn assert_no_sensitive_keys(value: &Value) -> laravel::Result<()> {
    match value {
        Value::Object(map) => {
            for (k, v) in map {
                let lower = k.to_ascii_lowercase();
                if SENSITIVE_KEY_FRAGMENTS.iter().any(|frag| lower.contains(frag)) {
                    laravel::abort!(500, "Blocked sensitive output key");
                }
                assert_no_sensitive_keys(v)?;
            }
            Ok(())
        }
        Value::Array(items) => {
            for item in items {
                assert_no_sensitive_keys(item)?;
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

#[allow(clippy::too_many_arguments)]
pub async fn execute_query_plan(
    workspace_id: Uuid,
    workspace_slug: &str,
    actor_id: i64,
    role: WorkspaceRole,
    functional_currency: &str,
    plan: &QueryPlan,
    range: Range,
    period_label: &str,
    timeout_ms: u32,
) -> laravel::Result<Value> {
    plan.validate()?;
    let started = std::time::Instant::now();
    let as_of = laravel::now().timestamp().to_string();

    let from = range.from;
    let to = range.to;
    let exclude_reversals = plan.filters.exclude_reversals;
    let original_currency = plan.currency_mode == CurrencyMode::Original;
    let account_type_strs = distinct(plan.filters.account_types.iter().map(|t| t.as_str()));
    let account_types_csv = join_csv(&account_type_strs);
    let account_ids_csv = join_uuids(&plan.filters.account_ids);
    let dimension_ids_csv = join_uuids(&plan.filters.dimension_ids);
    let tx_type_strs = distinct(plan.filters.transaction_types.iter().map(|t| t.as_str()));
    let tx_types_csv = join_csv(&tx_type_strs);

    let g1_dim = plan.group_by.first().map(|d| d.as_str()).unwrap_or("none").to_string();
    let g2_dim = plan.group_by.get(1).map(|d| d.as_str()).unwrap_or("none").to_string();
    let measure_mode = plan.measure.as_str().to_string();
    let order_mode = plan.order_by.as_str().to_string();
    let fetch_limit = i64::from(plan.limit) + 1;
    let max_refs = MAX_SOURCE_REFS;

    let snapshot: RawSnapshot =
        with_assistant_readonly_context(workspace_id, actor_id, role, timeout_ms, async move |_| {
            let snapshot_json: Option<String> = db::query!(
                "WITH filtered AS (
                     SELECT
                         journal_header_id,
                         entry_number,
                         entry_date,
                         CASE {g1_dim}
                             WHEN 'account' THEN account_id::text
                             WHEN 'account_type' THEN account_type
                             WHEN 'dimension' THEN CASE WHEN dimension_type <> 'location' THEN dimension_id::text ELSE 'unassigned' END
                             WHEN 'location' THEN COALESCE(location_dimension_id::text, CASE WHEN dimension_type = 'location' THEN dimension_id::text END, 'unassigned')
                             WHEN 'month' THEN to_char(entry_date, 'YYYY-MM')
                             WHEN 'transaction_type' THEN transaction_type
                             WHEN 'currency' THEN line_currency_code
                             ELSE NULL
                         END AS g1_key,
                         CASE {g1_dim}
                             WHEN 'account' THEN account_number || ' · ' || account_name
                             WHEN 'account_type' THEN account_type
                             WHEN 'dimension' THEN CASE WHEN dimension_type <> 'location' THEN dimension_name ELSE 'Unassigned' END
                             WHEN 'location' THEN COALESCE(location_dimension_name, CASE WHEN dimension_type = 'location' THEN dimension_name END, 'Unassigned')
                             WHEN 'month' THEN to_char(entry_date, 'YYYY-MM')
                             WHEN 'transaction_type' THEN transaction_type
                             WHEN 'currency' THEN line_currency_code
                             ELSE NULL
                         END AS g1_label,
                         CASE {g2_dim}
                             WHEN 'account' THEN account_id::text
                             WHEN 'account_type' THEN account_type
                             WHEN 'dimension' THEN CASE WHEN dimension_type <> 'location' THEN dimension_id::text ELSE 'unassigned' END
                             WHEN 'location' THEN COALESCE(location_dimension_id::text, CASE WHEN dimension_type = 'location' THEN dimension_id::text END, 'unassigned')
                             WHEN 'month' THEN to_char(entry_date, 'YYYY-MM')
                             WHEN 'transaction_type' THEN transaction_type
                             WHEN 'currency' THEN line_currency_code
                             ELSE NULL
                         END AS g2_key,
                         CASE {g2_dim}
                             WHEN 'account' THEN account_number || ' · ' || account_name
                             WHEN 'account_type' THEN account_type
                             WHEN 'dimension' THEN CASE WHEN dimension_type <> 'location' THEN dimension_name ELSE 'Unassigned' END
                             WHEN 'location' THEN COALESCE(location_dimension_name, CASE WHEN dimension_type = 'location' THEN dimension_name END, 'Unassigned')
                             WHEN 'month' THEN to_char(entry_date, 'YYYY-MM')
                             WHEN 'transaction_type' THEN transaction_type
                             WHEN 'currency' THEN line_currency_code
                             ELSE NULL
                         END AS g2_label,
                         CASE WHEN {original_currency} THEN foreign_debit ELSE debit END AS amt_debit,
                         CASE WHEN {original_currency} THEN foreign_credit ELSE credit END AS amt_credit,
                         normal_balance
                     FROM posted_ledger_lines
                     WHERE entry_date >= {from}
                       AND entry_date <= {to}
                       AND (NOT {exclude_reversals} OR (reverses_journal_id IS NULL AND reversed_by_journal_id IS NULL))
                       AND ({account_types_csv}::text IS NULL OR account_type = ANY(string_to_array({account_types_csv}, ',')))
                       AND ({measure_mode} <> 'net_income' OR account_type IN ('revenue', 'cost_of_revenue', 'expense', 'other_income', 'other_expense'))
                       AND ({account_ids_csv}::text IS NULL OR account_id = ANY(string_to_array({account_ids_csv}, ',')::uuid[]))
                       AND ({dimension_ids_csv}::text IS NULL OR dimension_id = ANY(string_to_array({dimension_ids_csv}, ',')::uuid[]) OR location_dimension_id = ANY(string_to_array({dimension_ids_csv}, ',')::uuid[]))
                       AND ({tx_types_csv}::text IS NULL OR transaction_type = ANY(string_to_array({tx_types_csv}, ',')))
                 ),
                 grouped AS (
                     SELECT
                         g1_key,
                         g1_label,
                         g2_key,
                         g2_label,
                         COALESCE(SUM(amt_debit), 0::numeric(20,8)) AS total_debit,
                         COALESCE(SUM(amt_credit), 0::numeric(20,8)) AS total_credit,
                         COALESCE(SUM(amt_debit - amt_credit), 0::numeric(20,8)) AS net_activity,
                         COALESCE(SUM(CASE WHEN normal_balance = 'credit' THEN amt_credit - amt_debit ELSE amt_debit - amt_credit END), 0::numeric(20,8)) AS balance_change,
                         COUNT(*)::bigint AS line_count,
                         COUNT(DISTINCT journal_header_id)::bigint AS journal_count
                     FROM filtered
                     GROUP BY g1_key, g1_label, g2_key, g2_label
                 ),
                 ordered_rows AS (
                     SELECT
                         g1_key,
                         g1_label,
                         g2_key,
                         g2_label,
                         total_debit,
                         total_credit,
                         net_activity,
                         balance_change,
                         line_count,
                         journal_count
                     FROM grouped
                     ORDER BY
                         CASE WHEN {order_mode} = 'measure_desc' THEN
                             CASE {measure_mode}
                                 WHEN 'net_income' THEN -net_activity
                                 WHEN 'balance_change' THEN balance_change
                                 WHEN 'net_activity' THEN net_activity
                                 WHEN 'total_debit' THEN total_debit
                                 WHEN 'total_credit' THEN total_credit
                                 WHEN 'line_count' THEN line_count::numeric(20,8)
                                 ELSE journal_count::numeric(20,8)
                             END
                         END DESC NULLS LAST,
                         CASE WHEN {order_mode} = 'measure_asc' THEN
                             CASE {measure_mode}
                                 WHEN 'net_income' THEN -net_activity
                                 WHEN 'balance_change' THEN balance_change
                                 WHEN 'net_activity' THEN net_activity
                                 WHEN 'total_debit' THEN total_debit
                                 WHEN 'total_credit' THEN total_credit
                                 WHEN 'line_count' THEN line_count::numeric(20,8)
                                 ELSE journal_count::numeric(20,8)
                             END
                         END ASC NULLS LAST,
                         CASE WHEN {order_mode} = 'group_desc' THEN g1_label END DESC NULLS LAST,
                         CASE WHEN {order_mode} = 'group_desc' THEN g1_key END DESC NULLS LAST,
                         CASE WHEN {order_mode} = 'group_desc' THEN g2_label END DESC NULLS LAST,
                         CASE WHEN {order_mode} = 'group_desc' THEN g2_key END DESC NULLS LAST,
                         g1_label ASC NULLS LAST,
                         g1_key ASC NULLS LAST,
                         g2_label ASC NULLS LAST,
                         g2_key ASC NULLS LAST
                     LIMIT {fetch_limit}
                 ),
                 totals AS (
                     SELECT
                         COALESCE(SUM(amt_debit), 0::numeric(20,8))::text AS total_debit,
                         COALESCE(SUM(amt_credit), 0::numeric(20,8))::text AS total_credit,
                         COALESCE(SUM(amt_debit - amt_credit), 0::numeric(20,8))::text AS net_activity,
                         COUNT(*)::bigint AS line_count,
                         COUNT(DISTINCT journal_header_id)::bigint AS journal_count
                     FROM filtered
                 ),
                 refs AS (
                     SELECT DISTINCT journal_header_id, entry_number, entry_date
                     FROM filtered
                     ORDER BY entry_date DESC, entry_number DESC, journal_header_id ASC
                     LIMIT {max_refs}
                 )
                 SELECT jsonb_build_object(
                     'rows', COALESCE((SELECT jsonb_agg(jsonb_build_object(
                         'g1_key', g1_key,
                         'g1_label', g1_label,
                         'g2_key', g2_key,
                         'g2_label', g2_label,
                         'total_debit', total_debit::text,
                         'total_credit', total_credit::text,
                         'net_activity', net_activity::text,
                         'balance_change', balance_change::text,
                         'line_count', line_count,
                         'journal_count', journal_count
                     )) FROM ordered_rows), '[]'::jsonb),
                     'totals', (SELECT to_jsonb(totals) FROM totals),
                     'refs', COALESCE((SELECT jsonb_agg(to_jsonb(refs)) FROM refs), '[]'::jsonb)
                 )::text"
            )
            .scalar()
            .await?;

            let raw = snapshot_json.ok_or_else(|| laravel::Error::msg("Missing query snapshot"))?;
            let parsed: RawSnapshot =
                serde_json::from_str(&raw).map_err(|e| laravel::Error::msg(format!("Snapshot decode failed: {e}")))?;
            Ok(parsed)
        })
        .await?;
    let (raw_rows, raw_totals, raw_refs) = (snapshot.rows, snapshot.totals, snapshot.refs);
    let (account_names, dimension_names) = filter_names(workspace_id, actor_id, role, &plan.filters).await?;

    let rows_truncated = raw_rows.len() > usize::from(plan.limit);
    let rows: Vec<QueryRowDto> = raw_rows
        .into_iter()
        .take(usize::from(plan.limit))
        .filter(|r| !(plan.group_by.is_empty() && r.line_count == 0))
        .map(|r| {
            let mut group_keys = Vec::with_capacity(plan.group_by.len());
            let mut group_labels = Vec::with_capacity(plan.group_by.len());
            if !plan.group_by.is_empty() {
                group_keys.push(r.g1_key.unwrap_or_else(|| "unassigned".to_string()));
                group_labels.push(r.g1_label.unwrap_or_else(|| "Unassigned".to_string()));
            }
            if plan.group_by.len() == 2 {
                group_keys.push(r.g2_key.unwrap_or_else(|| "unassigned".to_string()));
                group_labels.push(r.g2_label.unwrap_or_else(|| "Unassigned".to_string()));
            }
            let measure_value = match plan.measure {
                Measure::NetIncome => decimal_string(&(&r.total_credit - &r.total_debit)),
                Measure::BalanceChange => decimal_string(&r.balance_change),
                Measure::NetActivity => decimal_string(&r.net_activity),
                Measure::TotalDebit => decimal_string(&r.total_debit),
                Measure::TotalCredit => decimal_string(&r.total_credit),
                Measure::LineCount => r.line_count.to_string(),
                Measure::JournalCount => r.journal_count.to_string(),
            };
            QueryRowDto {
                group_keys,
                group_labels,
                measure_value,
                total_debit: decimal_string(&r.total_debit),
                total_credit: decimal_string(&r.total_credit),
                net_activity: decimal_string(&r.net_activity),
                line_count: r.line_count,
                journal_count: r.journal_count,
            }
        })
        .collect();

    let source_refs: Vec<SourceRefDto> = raw_refs
        .into_iter()
        .map(|r| SourceRefDto {
            id: r.journal_header_id,
            entry_number: r.entry_number,
            entry_date: r.entry_date,
            href: format!("/w/{workspace_slug}/transactions/{}", r.journal_header_id),
        })
        .collect();

    let show_scope_monetary = plan.currency_mode == CurrencyMode::Functional;
    let duration_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);

    let mut dto = QueryResultDto {
        kind: "query_result",
        operation: CODEMODE_QUERY_OP,
        exploratory: true,
        dataset: "posted_ledger_lines",
        measure: plan.measure.as_str(),
        measure_label: plan.measure.label(),
        group_by: plan.group_by.iter().map(|d| d.as_str()).collect(),
        currency_mode: plan.currency_mode.as_str(),
        functional_currency: functional_currency.to_string(),
        period_label: period_label.to_string(),
        from: range.from,
        to: range.to,
        status_scope: "posted",
        account_types: account_type_strs,
        transaction_types: tx_type_strs,
        account_filter_count: distinct(&plan.filters.account_ids).len(),
        account_names,
        dimension_filter_count: distinct(&plan.filters.dimension_ids).len(),
        dimension_names,
        exclude_reversals: plan.filters.exclude_reversals,
        as_of,
        duration_ms,
        returned_rows: rows.len(),
        rows,
        rows_truncated,
        bytes_truncated: false,
        total_matching_lines: raw_totals.line_count,
        total_matching_journals: raw_totals.journal_count,
        scope_net_activity: show_scope_monetary.then(|| decimal_string(&raw_totals.net_activity)),
        scope_total_debit: show_scope_monetary.then(|| decimal_string(&raw_totals.total_debit)),
        scope_total_credit: show_scope_monetary.then(|| decimal_string(&raw_totals.total_credit)),
        source_refs,
    };

    // Enforce 32 KiB response cap with headroom for caller envelope fields (card, scope, kind),
    // setting bytes_truncated separately from rows_truncated.
    let byte_budget = MAX_RESPONSE_BYTES - ENVELOPE_HEADROOM_BYTES;
    let mut serialized = json!(&dto);
    while serialized.to_string().len() > byte_budget && !dto.rows.is_empty() {
        dto.rows.pop();
        dto.returned_rows = dto.rows.len();
        dto.bytes_truncated = true;
        serialized = json!(&dto);
    }

    assert_no_sensitive_keys(&serialized)?;
    Ok(serialized)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_invalid_query_plans() {
        let mut plan = QueryPlan {
            dataset: Dataset::PostedLedgerLines,
            measure: Measure::NetActivity,
            group_by: vec![GroupDimension::Account, GroupDimension::Account],
            filters: QueryFilters::default(),
            currency_mode: CurrencyMode::Functional,
            order_by: OrderBy::MeasureDesc,
            limit: 50,
        };
        assert!(plan.validate().is_err(), "duplicate group_by must be rejected");

        plan.group_by = vec![
            GroupDimension::Account,
            GroupDimension::Month,
            GroupDimension::Dimension,
        ];
        assert!(plan.validate().is_err(), ">2 group_by dimensions must be rejected");

        plan.group_by = vec![GroupDimension::Account];
        plan.limit = 201;
        assert!(plan.validate().is_err(), "limit > 200 must be rejected");

        plan.limit = 50;
        plan.currency_mode = CurrencyMode::Original;
        assert!(
            plan.validate().is_err(),
            "original-currency monetary query without currency grouping must be rejected"
        );

        plan.group_by = vec![GroupDimension::Currency, GroupDimension::Account];
        assert!(plan.validate().is_ok());
    }

    #[test]
    fn a_change_in_balance_adds_only_accounts_that_increase_on_the_same_side() {
        use AccountTypeFilter::*;
        let accepted = |group_by: &[GroupDimension], account_types: &[AccountTypeFilter]| {
            QueryPlan {
                dataset: Dataset::PostedLedgerLines,
                measure: Measure::BalanceChange,
                group_by: group_by.to_vec(),
                filters: QueryFilters {
                    account_types: account_types.to_vec(),
                    ..QueryFilters::default()
                },
                currency_mode: CurrencyMode::Functional,
                order_by: OrderBy::MeasureDesc,
                limit: 50,
            }
            .validate()
            .is_ok()
        };

        for group_by in [
            &[][..],
            &[GroupDimension::Month],
            &[GroupDimension::Dimension],
            &[GroupDimension::Location],
            &[GroupDimension::TransactionType],
            &[GroupDimension::Currency],
        ] {
            assert!(!accepted(group_by, &[]), "{group_by:?} of every type");
            assert!(!accepted(group_by, &[Asset, Revenue]), "{group_by:?} of both sides");
            assert!(
                accepted(group_by, &[Asset, Expense, CostOfRevenue, OtherExpense]),
                "{group_by:?} of debit types"
            );
            assert!(
                accepted(group_by, &[Liability, Equity, Revenue, OtherIncome]),
                "{group_by:?} of credit types"
            );
        }
        for group in [GroupDimension::Account, GroupDimension::AccountType] {
            assert!(accepted(&[group], &[]), "{group:?}");
            assert!(
                accepted(&[GroupDimension::Month, group], &[Asset, Revenue]),
                "{group:?}"
            );
        }
    }

    #[test]
    fn sensitive_key_denylist_fails_closed() {
        let ok = json!({"kind": "query_result", "rows": [{"net_activity": "100.00"}]});
        assert!(assert_no_sensitive_keys(&ok).is_ok());

        for bad_key in [
            "password_hash",
            "workspace_secret",
            "api_token",
            "api_key_encrypted",
            "ciphertext",
            "approval_nonce",
            "email_otp",
            "db_credential",
            "private_key_pem",
        ] {
            let bad = json!({"nested": {bad_key: "x"}});
            assert!(
                assert_no_sensitive_keys(&bad).is_err(),
                "key {bad_key} must be rejected"
            );
        }
    }
}
