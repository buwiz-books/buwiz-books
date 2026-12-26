use std::collections::{HashMap, HashSet};

use laravel::db::{self, FromRow};
use laravel::numeric::Decimal;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use laravel::time::civil::Date;
use serde::{Deserialize, Serialize};

use crate::accounting::{is_debit_normal_type, mtd_range_in_timezone, parse_strict_decimal};
use crate::models::{Account, Dimension, Party};

pub const DEFAULT_GROUP_LIMIT: usize = 25;
pub const MAX_GROUP_LIMIT: usize = 200;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LedgerQueryFilter {
    pub account_id: Option<Uuid>,
    pub date_from: Option<Date>,
    pub date_to: Option<Date>,
    pub q: Option<String>,
    pub types: Vec<String>,
    pub statuses: Vec<String>,
    pub sources: Vec<String>,
    pub matched: Vec<String>,
    pub amount_min: Option<Decimal>,
    pub amount_max: Option<Decimal>,
    pub party_ids: Vec<Uuid>,
    pub department_ids: Vec<Uuid>,
    pub location_ids: Vec<Uuid>,
    pub account_ids: Vec<Uuid>,
}

#[derive(Debug, Clone, Serialize)]
pub struct LedgerDateRange {
    pub from: String,
    pub to: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct AccountBalanceSummary {
    pub balance: String,
    pub count: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct LedgerRowItem {
    pub id: Uuid,
    pub line_id: Option<Uuid>,
    /// `None` for a draft.
    pub entry_number: Option<String>,
    pub reference: Option<String>,
    pub entry_date: String,
    pub transaction_type: String,
    pub description: String,
    pub status: String,
    pub source: String,
    pub is_matched: bool,
    /// This entry cancels another one.
    pub is_reversal: bool,
    /// Another entry cancels this one.
    pub is_reversed: bool,
    pub line_count: usize,
    pub party_id: Option<Uuid>,
    pub party_name: Option<String>,
    pub category_account_id: Option<Uuid>,
    pub category_name: Option<String>,
    pub department_id: Option<Uuid>,
    pub department_name: Option<String>,
    pub location_id: Option<Uuid>,
    pub location_name: Option<String>,
    pub created_by_name: Option<String>,
    pub created_by_initials: Option<String>,
    pub debit: String,
    pub credit: String,
    pub foreign_debit: Option<String>,
    pub foreign_credit: Option<String>,
    pub running_balance: Option<String>,
    pub currency_code: String,
    pub functional_total_debit: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct AccountGroupItem {
    pub account_id: Uuid,
    pub account_name: String,
    pub account_number: Option<String>,
    pub account_type: String,
    pub account_subtype: Option<String>,
    pub parent_path: Vec<String>,
    pub balance: String,
    pub transaction_count: usize,
    pub transactions: Vec<LedgerRowItem>,
    pub has_more: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct LedgerReadResult {
    pub date_range: LedgerDateRange,
    pub account_balances: HashMap<Uuid, AccountBalanceSummary>,
    pub rows: Vec<LedgerRowItem>,
    pub opening_balance: Option<String>,
    pub groups: Vec<AccountGroupItem>,
}

#[derive(Debug, Clone, Serialize)]
pub struct GroupedPageResult {
    pub transactions: Vec<LedgerRowItem>,
    pub has_more: bool,
}

#[derive(Debug, Clone, FromRow)]
struct LedgerHeaderRow {
    id: Uuid,
    entry_number: Option<String>,
    entry_date: Date,
    transaction_type: String,
    status: String,
    source: String,
    description: String,
    reference: Option<String>,
    currency_code: String,
    party_id: Option<Uuid>,
    reverses_journal_id: Option<Uuid>,
    reversed_by_journal_id: Option<Uuid>,
    created_by_name: Option<String>,
    created_at: Timestamp,
}

#[derive(Debug, Clone, FromRow)]
struct LedgerLineRow {
    id: Uuid,
    journal_header_id: Uuid,
    account_id: Uuid,
    description: Option<String>,
    debit: Decimal,
    credit: Decimal,
    foreign_debit: Decimal,
    foreign_credit: Decimal,
    party_id: Option<Uuid>,
    dimension_id: Option<Uuid>,
    location_dimension_id: Option<Uuid>,
    is_matched: bool,
}

#[derive(Debug, Clone, FromRow)]
struct AccountBalanceRow {
    account_id: Uuid,
    total_debit: Decimal,
    total_credit: Decimal,
}

pub fn default_workspace_month_range(timezone: &str) -> (Date, Date) {
    let (month_start, _) = mtd_range_in_timezone(Timestamp::now(), timezone);
    let days_in_month = month_start.days_in_month();
    let month_end = Date::new(month_start.year(), month_start.month(), days_in_month).unwrap_or(month_start);
    (month_start, month_end)
}

pub fn parse_csv_strings(raw: Option<&str>) -> Vec<String> {
    raw.unwrap_or_default()
        .split(',')
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect()
}

pub fn parse_csv_uuids(raw: Option<&str>) -> laravel::Result<Vec<Uuid>> {
    let mut out = Vec::new();
    for part in raw.unwrap_or_default().split(',') {
        let trimmed = part.trim();
        if trimmed.is_empty() {
            continue;
        }
        let id = Uuid::parse_str(trimmed)
            .map_err(|_| laravel::Error::msg(format!("Invalid UUID filter value: {trimmed}")))?;
        out.push(id);
    }
    Ok(out)
}

pub fn parse_optional_date(raw: Option<&str>, field: &str) -> laravel::Result<Option<Date>> {
    let Some(val) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    let parsed: Date = val
        .parse()
        .map_err(|_| laravel::Error::msg(format!("Invalid {field} date '{val}'; expected YYYY-MM-DD")))?;
    Ok(Some(parsed))
}

pub fn parse_optional_decimal(raw: Option<&str>, field: &str) -> laravel::Result<Option<Decimal>> {
    let Some(val) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    let dec = parse_strict_decimal(val).map_err(|_| laravel::Error::msg(format!("Invalid {field} decimal '{val}'")))?;
    Ok(Some(dec))
}

fn initials_for_name(name: &str) -> String {
    let parts: Vec<&str> = name.split_whitespace().filter(|p| !p.is_empty()).collect();
    match parts.len() {
        0 => String::new(),
        1 => parts[0].chars().take(2).collect::<String>().to_ascii_uppercase(),
        _ => {
            let first = parts[0].chars().next().unwrap_or_default();
            let last = parts[parts.len() - 1].chars().next().unwrap_or_default();
            format!("{first}{last}").to_ascii_uppercase()
        }
    }
}

fn format_money(d: &Decimal) -> String {
    let norm = d.normalized();
    let s = norm.to_string();
    match s.split_once('.') {
        None => format!("{s}.00"),
        Some((_, frac)) if frac.len() == 1 => format!("{s}0"),
        Some(_) => s,
    }
}

fn signed_balance(account_type: &str, debit: &Decimal, credit: &Decimal) -> Decimal {
    if is_debit_normal_type(account_type) {
        debit.clone() - credit.clone()
    } else {
        credit.clone() - debit.clone()
    }
}

fn resolve_effective_source(header: &LedgerHeaderRow, any_line_matched: bool) -> String {
    if header.source != "manual" {
        return header.source.clone();
    }
    if header.reverses_journal_id.is_some() {
        return "system".to_string();
    }
    if any_line_matched {
        return "reconciliation".to_string();
    }
    "manual".to_string()
}

fn resolve_line_dimensions<'a>(
    line: &LedgerLineRow,
    dimensions_by_id: &'a HashMap<Uuid, &'a Dimension>,
) -> (Option<Uuid>, Option<String>, Option<Uuid>, Option<String>) {
    let mut dept_id = None;
    let mut dept_name = None;
    let mut loc_id = None;
    let mut loc_name = None;

    if let Some(dim_id) = line.dimension_id
        && let Some(dim) = dimensions_by_id.get(&dim_id)
    {
        if dim.dimension_type == "location" {
            loc_id = Some(dim.id);
            loc_name = Some(dim.name.clone());
        } else if dim.dimension_type == "department" {
            dept_id = Some(dim.id);
            dept_name = Some(dim.name.clone());
        }
    }
    if let Some(loc_dim_id) = line.location_dimension_id
        && let Some(dim) = dimensions_by_id.get(&loc_dim_id)
    {
        loc_id = Some(dim.id);
        loc_name = Some(dim.name.clone());
    }

    (dept_id, dept_name, loc_id, loc_name)
}

fn build_parent_path(account: &Account, accounts_by_id: &HashMap<Uuid, &Account>) -> Vec<String> {
    let mut path = Vec::new();
    let mut cursor = account.parent_id;
    let mut seen = HashSet::new();
    while let Some(pid) = cursor {
        if !seen.insert(pid) {
            break;
        }
        let Some(parent) = accounts_by_id.get(&pid) else {
            break;
        };
        path.push(parent.name.clone());
        cursor = parent.parent_id;
    }
    path.reverse();
    path
}

fn counter_account_for_line<'a>(
    line: &LedgerLineRow,
    all_journal_lines: &[LedgerLineRow],
    accounts_by_id: &'a HashMap<Uuid, &'a Account>,
) -> (Option<Uuid>, Option<String>) {
    let other_accounts: Vec<Uuid> = all_journal_lines
        .iter()
        .filter(|l| l.id != line.id && l.account_id != line.account_id)
        .map(|l| l.account_id)
        .collect();
    let unique: HashSet<Uuid> = other_accounts.iter().copied().collect();
    if unique.len() == 1
        && let Some(&other_id) = other_accounts.first()
        && let Some(acct) = accounts_by_id.get(&other_id)
    {
        return (Some(acct.id), Some(acct.name.clone()));
    }
    if unique.len() > 1 {
        return (None, Some(format!("Split ({} accounts)", unique.len())));
    }
    if let Some(acct) = accounts_by_id.get(&line.account_id) {
        return (Some(acct.id), Some(acct.name.clone()));
    }
    (None, None)
}

pub struct LedgerReadContext<'a> {
    pub workspace_id: Uuid,
    pub timezone: &'a str,
    pub functional_currency: &'a str,
    pub accounts: &'a [Account],
    pub parties: &'a [Party],
    pub dimensions: &'a [Dimension],
}

pub struct LedgerReadService;

#[derive(Debug, Clone, Serialize)]
pub struct JournalRef {
    pub id: Uuid,
    /// `None` for a draft.
    pub number: Option<String>,
    pub date: Date,
}

#[derive(Debug, Clone, Serialize)]
pub struct LargestJournalEntry {
    pub id: Uuid,
    pub number: String,
    pub date: Date,
    pub transaction_type: String,
    pub description: String,
    pub account_types: Vec<String>,
    pub amount: Decimal,
}

pub struct LargestJournals {
    pub amount: Decimal,
    pub count: usize,
    pub entries: Vec<LargestJournalEntry>,
    pub journals: Vec<JournalRef>,
}

pub struct AccountActivity {
    pub debit: Decimal,
    pub credit: Decimal,
    pub net: Decimal,
    pub opening: Decimal,
    pub closing: Decimal,
    pub count: usize,
    pub journals: Vec<JournalRef>,
}

impl LedgerReadService {
    /// Same account, functional amounts and posted balance rules as flat Ledger.
    /// Aggregate before limiting evidence, including multiple lines on one journal.
    pub async fn activity(
        ws: Uuid,
        account: Uuid,
        from: Date,
        to: Date,
        status: &str,
        limit: u32,
    ) -> laravel::Result<AccountActivity> {
        #[derive(FromRow)]
        struct Row {
            account_type: String,
            opening_debit: Decimal,
            opening_credit: Decimal,
            closing_debit: Decimal,
            closing_credit: Decimal,
            debit: Decimal,
            credit: Decimal,
            journal_count: i64,
            journal_id: Option<Uuid>,
            entry_number: Option<String>,
            entry_date: Option<Date>,
        }
        let limit = i64::from(limit.max(1));
        let rows: Vec<Row> = db::query!(
            "WITH journals AS (
                SELECT h.id, h.entry_number, h.entry_date, h.status, SUM(l.debit) AS debit, SUM(l.credit) AS credit
                FROM journal_lines l JOIN journal_headers h ON h.id=l.journal_header_id
                WHERE l.workspace_id={ws} AND h.workspace_id={ws} AND l.account_id={account}
                  AND h.entry_date <= {to} AND (h.status='posted' OR (h.entry_date >= {from} AND h.status={status}))
                GROUP BY h.id
            ), balances AS (
                SELECT COALESCE(SUM(debit) FILTER (WHERE entry_date < {from}),0) AS opening_debit,
                       COALESCE(SUM(credit) FILTER (WHERE entry_date < {from}),0) AS opening_credit,
                       COALESCE(SUM(debit),0) AS closing_debit, COALESCE(SUM(credit),0) AS closing_credit
                FROM journals WHERE status='posted'
            ), matches AS (
                SELECT id AS journal_id, entry_number, entry_date, COUNT(*) OVER () AS journal_count,
                       SUM(debit) OVER () AS debit, SUM(credit) OVER () AS credit
                FROM journals WHERE entry_date >= {from} AND status={status}
                ORDER BY entry_date DESC, id DESC LIMIT {limit}
            )
            SELECT a.account_type,b.*,m.journal_id,m.entry_number,m.entry_date,
                   COALESCE(m.debit,0) AS debit, COALESCE(m.credit,0) AS credit,
                   COALESCE(m.journal_count,0) AS journal_count
            FROM accounts a CROSS JOIN balances b LEFT JOIN matches m ON true
            WHERE a.workspace_id={ws} AND a.id={account}
            ORDER BY m.entry_date DESC,m.journal_id DESC"
        )
        .select_as()
        .await?;
        let Some(row) = rows.first() else {
            laravel::abort!(403, "Account unavailable")
        };
        let signed = |d, c| signed_balance(&row.account_type, d, c);
        Ok(AccountActivity {
            opening: signed(&row.opening_debit, &row.opening_credit),
            closing: signed(&row.closing_debit, &row.closing_credit),
            net: signed(&row.debit, &row.credit),
            debit: row.debit.clone(),
            credit: row.credit.clone(),
            count: row.journal_count as usize,
            journals: rows
                .into_iter()
                .filter_map(|r| {
                    Some(JournalRef {
                        id: r.journal_id?,
                        number: r.entry_number,
                        date: r.entry_date?,
                    })
                })
                .collect(),
        })
    }

    pub async fn query(ctx: &LedgerReadContext<'_>, filter: &LedgerQueryFilter) -> laravel::Result<LedgerReadResult> {
        Self::query_with_limit(ctx, filter, Some(DEFAULT_GROUP_LIMIT)).await
    }

    pub async fn query_with_limit(
        ctx: &LedgerReadContext<'_>,
        filter: &LedgerQueryFilter,
        group_limit: Option<usize>,
    ) -> laravel::Result<LedgerReadResult> {
        let ws_id = ctx.workspace_id;
        let timezone = ctx.timezone;
        let functional_currency = ctx.functional_currency;
        let accounts = ctx.accounts;
        let parties = ctx.parties;
        let dimensions = ctx.dimensions;
        let (default_from, default_to) = default_workspace_month_range(timezone);
        let (date_from, date_to) = match (filter.date_from, filter.date_to) {
            (Some(f), Some(t)) => (f, t),
            (Some(f), None) => (f, default_to.max(f)),
            (None, Some(t)) => (default_from.min(t), t),
            (None, None) => (default_from, default_to),
        };
        if date_from > date_to {
            return Err(laravel::Error::msg("date_from must be on or before date_to"));
        }

        let accounts_by_id: HashMap<Uuid, &Account> = accounts.iter().map(|a| (a.id, a)).collect();
        let parties_by_id: HashMap<Uuid, &Party> = parties.iter().map(|p| (p.id, p)).collect();
        let dimensions_by_id: HashMap<Uuid, &Dimension> = dimensions.iter().map(|d| (d.id, d)).collect();

        // 1. Per-account ending balances as of date_to (all posted entries <= date_to)
        let balance_rows: Vec<AccountBalanceRow> = db::query!(
            "SELECT jl.account_id,
                    COALESCE(SUM(jl.debit), 0) AS total_debit,
                    COALESCE(SUM(jl.credit), 0) AS total_credit
             FROM journal_lines jl
             JOIN journal_headers jh ON jh.id = jl.journal_header_id
             WHERE jl.workspace_id = {ws_id}
               AND jh.workspace_id = {ws_id}
               AND jh.status = 'posted'
               AND jh.entry_date <= {date_to}
             GROUP BY jl.account_id"
        )
        .select_as()
        .await?;

        let mut ending_balance_by_account: HashMap<Uuid, Decimal> = HashMap::new();
        for row in balance_rows {
            if let Some(acct) = accounts_by_id.get(&row.account_id) {
                ending_balance_by_account.insert(
                    row.account_id,
                    signed_balance(&acct.account_type, &row.total_debit, &row.total_credit),
                );
            }
        }

        // 2. Load journal headers & lines in [date_from, date_to]
        let headers: Vec<LedgerHeaderRow> = db::query!(
            "SELECT jh.id, jh.entry_number, jh.entry_date, jh.transaction_type, jh.status,
                    jh.source, jh.description, jh.reference, jh.currency_code, jh.party_id,
                    jh.reverses_journal_id, jh.reversed_by_journal_id, u.name AS created_by_name, jh.created_at
             FROM journal_headers jh
             LEFT JOIN users u ON u.id = jh.created_by
             WHERE jh.workspace_id = {ws_id}
               AND jh.entry_date >= {date_from}
               AND jh.entry_date <= {date_to}
             ORDER BY jh.entry_date DESC, jh.created_at DESC, jh.id DESC"
        )
        .select_as()
        .await?;

        let all_lines: Vec<LedgerLineRow> = db::query!(
            "SELECT jl.id, jl.journal_header_id, jl.account_id, jl.description,
                    jl.debit, jl.credit, jl.foreign_debit, jl.foreign_credit,
                    jl.party_id, jl.dimension_id, jl.location_dimension_id,
                    EXISTS (
                        SELECT 1 FROM reconciliation_matches rm
                        WHERE rm.workspace_id = {ws_id}
                          AND rm.journal_line_id = jl.id
                    ) AS is_matched
             FROM journal_lines jl
             JOIN journal_headers jh ON jh.id = jl.journal_header_id
             WHERE jl.workspace_id = {ws_id}
               AND jh.workspace_id = {ws_id}
               AND jh.entry_date >= {date_from}
               AND jh.entry_date <= {date_to}
             ORDER BY jl.line_number ASC"
        )
        .select_as()
        .await?;

        let mut lines_by_header: HashMap<Uuid, Vec<LedgerLineRow>> = HashMap::new();
        for line in all_lines {
            lines_by_header.entry(line.journal_header_id).or_default().push(line);
        }

        // 3. Build filtered account-scoped rows
        let q_lower = filter
            .q
            .as_deref()
            .map(|s| s.trim().to_lowercase())
            .filter(|s| !s.is_empty());
        let account_filter_set: HashSet<Uuid> = filter.account_ids.iter().copied().collect();
        let party_filter_set: HashSet<Uuid> = filter.party_ids.iter().copied().collect();
        let dept_filter_set: HashSet<Uuid> = filter.department_ids.iter().copied().collect();
        let loc_filter_set: HashSet<Uuid> = filter.location_ids.iter().copied().collect();

        let mut rows_by_account: HashMap<Uuid, Vec<(Date, Timestamp, LedgerRowItem)>> = HashMap::new();
        let mut count_by_account: HashMap<Uuid, usize> = HashMap::new();

        for header in &headers {
            if !filter.types.is_empty() && !filter.types.iter().any(|t| t == &header.transaction_type) {
                continue;
            }
            if !filter.statuses.is_empty() && !filter.statuses.iter().any(|s| s == &header.status) {
                continue;
            }

            let Some(jlines) = lines_by_header.get(&header.id) else {
                continue;
            };
            let any_line_matched = jlines.iter().any(|l| l.is_matched);
            let effective_source = resolve_effective_source(header, any_line_matched);

            if !filter.sources.is_empty() && !filter.sources.iter().any(|s| s == &effective_source) {
                continue;
            }

            let func_total_debit = jlines.iter().fold(Decimal::from(0), |acc, l| acc + l.debit.clone());
            let created_by_initials = header.created_by_name.as_deref().map(initials_for_name);

            for line in jlines {
                if !account_filter_set.is_empty() && !account_filter_set.contains(&line.account_id) {
                    continue;
                }

                // Matched filter
                if !filter.matched.is_empty() {
                    let want_matched = filter.matched.iter().any(|m| m == "matched");
                    let want_unmatched = filter.matched.iter().any(|m| m == "unmatched");
                    let line_matched = line.is_matched || any_line_matched;
                    if want_matched && !want_unmatched && !line_matched {
                        continue;
                    }
                    if want_unmatched && !want_matched && line_matched {
                        continue;
                    }
                }

                // Party resolution & filter
                let eff_party_id = line.party_id.or(header.party_id);
                let eff_party_name = eff_party_id
                    .and_then(|pid| parties_by_id.get(&pid))
                    .map(|p| p.name.clone());
                if !party_filter_set.is_empty() && !eff_party_id.is_some_and(|pid| party_filter_set.contains(&pid)) {
                    continue;
                }

                // Department / Location resolution & filter
                let (dept_id, dept_name, loc_id, loc_name) = resolve_line_dimensions(line, &dimensions_by_id);
                if !dept_filter_set.is_empty() && !dept_id.is_some_and(|id| dept_filter_set.contains(&id)) {
                    continue;
                }
                if !loc_filter_set.is_empty() && !loc_id.is_some_and(|id| loc_filter_set.contains(&id)) {
                    continue;
                }

                // Amount filter (exact Decimal on functional line magnitude = max(line.debit, line.credit))
                let is_foreign_entry = !header.currency_code.eq_ignore_ascii_case(functional_currency);
                let line_amount = if line.debit >= line.credit {
                    line.debit.clone()
                } else {
                    line.credit.clone()
                };
                if let Some(min_a) = &filter.amount_min
                    && &line_amount < min_a
                {
                    continue;
                }
                if let Some(max_a) = &filter.amount_max
                    && &line_amount > max_a
                {
                    continue;
                }

                let (cat_id, cat_name) = counter_account_for_line(line, jlines, &accounts_by_id);
                let line_acct = accounts_by_id.get(&line.account_id);
                let cat_acct = cat_id.and_then(|id| accounts_by_id.get(&id));

                // Search query q across entry_number, description, reference, party_name, line description, account & category name/number
                if let Some(ref needle) = q_lower {
                    let matches_q = header
                        .entry_number
                        .as_deref()
                        .is_some_and(|n| n.to_lowercase().contains(needle))
                        || header.description.to_lowercase().contains(needle)
                        || header
                            .reference
                            .as_deref()
                            .is_some_and(|r| r.to_lowercase().contains(needle))
                        || eff_party_name
                            .as_deref()
                            .is_some_and(|p| p.to_lowercase().contains(needle))
                        || line
                            .description
                            .as_deref()
                            .is_some_and(|d| d.to_lowercase().contains(needle))
                        || line_acct.is_some_and(|a| {
                            a.name.to_lowercase().contains(needle) || a.account_number.to_lowercase().contains(needle)
                        })
                        || cat_acct.is_some_and(|a| a.account_number.to_lowercase().contains(needle))
                        || cat_name.as_deref().is_some_and(|c| c.to_lowercase().contains(needle));
                    if !matches_q {
                        continue;
                    }
                }

                *count_by_account.entry(line.account_id).or_insert(0) += 1;
                if filter.account_id.is_some_and(|target| line.account_id != target) {
                    continue;
                }
                rows_by_account.entry(line.account_id).or_default().push((
                    header.entry_date,
                    header.created_at,
                    LedgerRowItem {
                        id: header.id,
                        line_id: Some(line.id),
                        entry_number: header.entry_number.clone(),
                        reference: header.reference.clone(),
                        entry_date: header.entry_date.to_string(),
                        transaction_type: header.transaction_type.clone(),
                        description: header.description.clone(),
                        status: header.status.clone(),
                        source: effective_source.clone(),
                        is_matched: line.is_matched || any_line_matched,
                        is_reversal: header.reverses_journal_id.is_some(),
                        is_reversed: header.reversed_by_journal_id.is_some(),
                        line_count: jlines.len(),
                        party_id: eff_party_id,
                        party_name: eff_party_name,
                        category_account_id: cat_id,
                        category_name: cat_name,
                        department_id: dept_id,
                        department_name: dept_name,
                        location_id: loc_id,
                        location_name: loc_name,
                        created_by_name: header.created_by_name.clone(),
                        created_by_initials: created_by_initials.clone(),
                        debit: format_money(&line.debit),
                        credit: format_money(&line.credit),
                        foreign_debit: (is_foreign_entry && line.foreign_debit > Decimal::from(0))
                            .then(|| format_money(&line.foreign_debit)),
                        foreign_credit: (is_foreign_entry && line.foreign_credit > Decimal::from(0))
                            .then(|| format_money(&line.foreign_credit)),
                        running_balance: None,
                        currency_code: header.currency_code.clone(),
                        functional_total_debit: Some(format_money(&func_total_debit)),
                    },
                ));
            }
        }

        // 4. Build account_balances map for all active accounts
        let mut account_balances: HashMap<Uuid, AccountBalanceSummary> = HashMap::new();
        for acct in accounts {
            let bal = ending_balance_by_account
                .get(&acct.id)
                .cloned()
                .unwrap_or_else(|| Decimal::from(0));
            let count = count_by_account.get(&acct.id).copied().unwrap_or(0);
            account_balances.insert(
                acct.id,
                AccountBalanceSummary {
                    balance: format_money(&bal),
                    count,
                },
            );
        }

        // 5. Single-account flat view (with exact opening_balance & ASC-computed running_balance) vs grouped view
        if let Some(target_acct_id) = filter.account_id {
            let acct_type = accounts_by_id
                .get(&target_acct_id)
                .map(|a| a.account_type.as_str())
                .unwrap_or("asset");

            let opening_row: Option<AccountBalanceRow> = db::query!(
                "SELECT jl.account_id,
                        COALESCE(SUM(jl.debit), 0) AS total_debit,
                        COALESCE(SUM(jl.credit), 0) AS total_credit
                 FROM journal_lines jl
                 JOIN journal_headers jh ON jh.id = jl.journal_header_id
                 WHERE jl.workspace_id = {ws_id}
                   AND jh.workspace_id = {ws_id}
                   AND jl.account_id = {target_acct_id}
                   AND jh.status = 'posted'
                   AND jh.entry_date < {date_from}
                 GROUP BY jl.account_id"
            )
            .select_as()
            .await?
            .into_iter()
            .next();

            let opening_dec = opening_row
                .as_ref()
                .map(|r| signed_balance(acct_type, &r.total_debit, &r.total_credit))
                .unwrap_or_else(|| Decimal::from(0));

            // Compute true chronological running_balance across ALL lines for target_acct_id in
            // [date_from, date_to] starting from opening_dec BEFORE applying non-date row filters.
            let mut full_timeline: Vec<(Date, Timestamp, Uuid, Uuid, bool, &Decimal, &Decimal)> = Vec::new();
            for header in &headers {
                if let Some(jlines) = lines_by_header.get(&header.id) {
                    let is_posted = header.status == "posted";
                    for line in jlines {
                        if line.account_id == target_acct_id {
                            full_timeline.push((
                                header.entry_date,
                                header.created_at,
                                header.id,
                                line.id,
                                is_posted,
                                &line.debit,
                                &line.credit,
                            ));
                        }
                    }
                }
            }
            full_timeline.sort_by(|a, b| {
                a.0.cmp(&b.0)
                    .then_with(|| a.1.cmp(&b.1))
                    .then_with(|| a.2.cmp(&b.2))
                    .then_with(|| a.3.cmp(&b.3))
            });

            let mut running = opening_dec.clone();
            let mut running_balance_by_line: HashMap<Uuid, String> = HashMap::with_capacity(full_timeline.len());
            for (_, _, _, line_id, is_posted, debit, credit) in full_timeline {
                if is_posted {
                    running += signed_balance(acct_type, debit, credit);
                }
                running_balance_by_line.insert(line_id, format_money(&running));
            }

            let mut acct_rows = rows_by_account.remove(&target_acct_id).unwrap_or_default();
            for (_, _, row) in &mut acct_rows {
                row.running_balance = row.line_id.and_then(|lid| running_balance_by_line.get(&lid).cloned());
            }
            // Present in DESC display order (newest first)
            acct_rows.sort_by(|a, b| {
                b.0.cmp(&a.0)
                    .then_with(|| b.1.cmp(&a.1))
                    .then_with(|| b.2.id.cmp(&a.2.id))
                    .then_with(|| b.2.line_id.cmp(&a.2.line_id))
            });

            let rows: Vec<LedgerRowItem> = acct_rows.into_iter().map(|(_, _, r)| r).collect();
            return Ok(LedgerReadResult {
                date_range: LedgerDateRange {
                    from: date_from.to_string(),
                    to: date_to.to_string(),
                },
                account_balances,
                rows,
                opening_balance: Some(format_money(&opening_dec)),
                groups: Vec::new(),
            });
        }

        // Grouped view (one group per account with >= 1 matching line, sorted by account_number)
        let mut sorted_accounts: Vec<&Account> = accounts.iter().collect();
        sorted_accounts.sort_by(|a, b| {
            a.account_number
                .cmp(&b.account_number)
                .then_with(|| a.name.cmp(&b.name))
        });

        let mut groups = Vec::new();
        for acct in sorted_accounts {
            let Some(mut acct_rows) = rows_by_account.remove(&acct.id) else {
                continue;
            };
            if acct_rows.is_empty() {
                continue;
            }
            acct_rows.sort_by(|a, b| {
                b.0.cmp(&a.0)
                    .then_with(|| b.1.cmp(&a.1))
                    .then_with(|| b.2.id.cmp(&a.2.id))
                    .then_with(|| b.2.line_id.cmp(&a.2.line_id))
            });
            let total_count = acct_rows.len();
            let has_more = group_limit.is_some_and(|lim| total_count > lim);
            let transactions: Vec<LedgerRowItem> = match group_limit {
                Some(lim) => acct_rows.into_iter().take(lim).map(|(_, _, r)| r).collect(),
                None => acct_rows.into_iter().map(|(_, _, r)| r).collect(),
            };
            let bal = ending_balance_by_account
                .get(&acct.id)
                .cloned()
                .unwrap_or_else(|| Decimal::from(0));

            groups.push(AccountGroupItem {
                account_id: acct.id,
                account_name: acct.name.clone(),
                account_number: Some(acct.account_number.clone()),
                account_type: acct.account_type.clone(),
                account_subtype: acct.subtype.clone(),
                parent_path: build_parent_path(acct, &accounts_by_id),
                balance: format_money(&bal),
                transaction_count: total_count,
                transactions,
                has_more,
            });
        }

        Ok(LedgerReadResult {
            date_range: LedgerDateRange {
                from: date_from.to_string(),
                to: date_to.to_string(),
            },
            account_balances,
            rows: Vec::new(),
            opening_balance: None,
            groups,
        })
    }

    pub async fn grouped_page(
        ctx: &LedgerReadContext<'_>,
        account_id: Uuid,
        base_filter: &LedgerQueryFilter,
        offset: usize,
        limit: usize,
    ) -> laravel::Result<GroupedPageResult> {
        let clamped_limit = limit.clamp(1, MAX_GROUP_LIMIT);
        let mut scoped = base_filter.clone();
        scoped.account_id = Some(account_id);
        let res = Self::query(ctx, &scoped).await?;
        let total = res.rows.len();
        let page: Vec<LedgerRowItem> = res.rows.into_iter().skip(offset).take(clamped_limit).collect();
        let has_more = offset.saturating_add(page.len()) < total;
        Ok(GroupedPageResult {
            transactions: page,
            has_more,
        })
    }

    fn collect_largest_journals(rows: Vec<LargestJournalRow>, limit: u32) -> LargestJournals {
        let count = rows.first().map_or(0, |r| r.tie_count as usize);
        let amount = rows.first().map_or_else(|| Decimal::from(0), |r| r.amount.clone());
        let cap = limit as usize;
        let mut entries = Vec::with_capacity(rows.len().min(cap));
        let mut journals = Vec::with_capacity(rows.len().min(cap));
        for row in rows.into_iter().take(cap) {
            journals.push(JournalRef {
                id: row.journal_id,
                number: Some(row.entry_number.clone()),
                date: row.entry_date,
            });
            entries.push(LargestJournalEntry {
                id: row.journal_id,
                number: row.entry_number,
                date: row.entry_date,
                transaction_type: row.transaction_type,
                description: row.description,
                account_types: row.account_types,
                amount: row.amount,
            });
        }
        LargestJournals {
            amount,
            count,
            entries,
            journals,
        }
    }

    /// Highest posted expense journal(s) in `[from, to]`, preserving ties from one atomic snapshot.
    pub async fn largest_expense(ws: Uuid, from: Date, to: Date, limit: u32) -> laravel::Result<LargestJournals> {
        if to < from {
            return Err(laravel::Error::msg("Report end date must be on or after start date"));
        }
        let query_limit = i64::from(limit.max(1));
        let rows: Vec<LargestJournalRow> = db::query!(
            "WITH per_journal AS (
                 SELECT jh.id AS journal_id,
                        jh.entry_number,
                        jh.entry_date,
                        jh.transaction_type,
                        jh.description,
                        SUM(jl.debit - jl.credit) AS amount,
                        JSONB_AGG(DISTINCT a.account_type ORDER BY a.account_type) AS account_types
                 FROM journal_headers jh
                 INNER JOIN journal_lines jl ON jl.journal_header_id = jh.id AND jl.workspace_id = {ws}
                 INNER JOIN accounts a ON a.id = jl.account_id AND a.workspace_id = {ws}
                 WHERE jh.workspace_id = {ws}
                   AND jh.status = 'posted'
                   AND jh.entry_date >= {from}
                   AND jh.entry_date <= {to}
                   AND a.account_type IN ('expense', 'cost_of_revenue', 'other_expense')
                   AND NOT EXISTS (
                       SELECT 1
                       FROM journal_headers rev
                       WHERE rev.id = jh.reversed_by_journal_id
                         AND rev.workspace_id = {ws}
                         AND rev.status = 'posted'
                         AND rev.entry_date >= {from}
                         AND rev.entry_date <= {to}
                   )
                 GROUP BY jh.id, jh.entry_number, jh.entry_date, jh.transaction_type, jh.description
                 HAVING SUM(jl.debit - jl.credit) > 0
             ),
             ranked AS (
                 SELECT journal_id, entry_number, entry_date, transaction_type, description, amount, account_types
                 FROM per_journal
                 WHERE amount = (SELECT MAX(amount) FROM per_journal)
             )
             SELECT journal_id, entry_number, entry_date, transaction_type, description, amount, account_types,
                    COUNT(*) OVER () AS tie_count
             FROM ranked
             ORDER BY entry_date DESC, entry_number ASC, journal_id ASC
             LIMIT {query_limit}"
        )
        .select_as()
        .await?;

        Ok(Self::collect_largest_journals(rows, limit))
    }

    /// Highest posted journal(s) by total functional debit in `[from, to]`, preserving ties from one atomic snapshot.
    pub async fn largest_journal(ws: Uuid, from: Date, to: Date, limit: u32) -> laravel::Result<LargestJournals> {
        if to < from {
            return Err(laravel::Error::msg("Report end date must be on or after start date"));
        }
        let query_limit = i64::from(limit.max(1));
        let rows: Vec<LargestJournalRow> = db::query!(
            "WITH per_journal AS (
                 SELECT jh.id AS journal_id,
                        jh.entry_number,
                        jh.entry_date,
                        jh.transaction_type,
                        jh.description,
                        SUM(jl.debit) AS amount,
                        JSONB_AGG(DISTINCT a.account_type ORDER BY a.account_type) AS account_types
                 FROM journal_headers jh
                 INNER JOIN journal_lines jl ON jl.journal_header_id = jh.id AND jl.workspace_id = {ws}
                 INNER JOIN accounts a ON a.id = jl.account_id AND a.workspace_id = {ws}
                 WHERE jh.workspace_id = {ws}
                   AND jh.status = 'posted'
                   AND jh.entry_date >= {from}
                   AND jh.entry_date <= {to}
                   AND NOT EXISTS (
                       SELECT 1
                       FROM journal_headers other
                       WHERE other.id IN (jh.reversed_by_journal_id, jh.reverses_journal_id)
                         AND other.workspace_id = {ws}
                         AND other.status = 'posted'
                         AND other.entry_date >= {from}
                         AND other.entry_date <= {to}
                   )
                 GROUP BY jh.id, jh.entry_number, jh.entry_date, jh.transaction_type, jh.description
                 HAVING SUM(jl.debit) > 0
             ),
             ranked AS (
                 SELECT journal_id, entry_number, entry_date, transaction_type, description, amount, account_types
                 FROM per_journal
                 WHERE amount = (SELECT MAX(amount) FROM per_journal)
             )
             SELECT journal_id, entry_number, entry_date, transaction_type, description, amount, account_types,
                    COUNT(*) OVER () AS tie_count
             FROM ranked
             ORDER BY entry_date DESC, entry_number ASC, journal_id ASC
             LIMIT {query_limit}"
        )
        .select_as()
        .await?;

        Ok(Self::collect_largest_journals(rows, limit))
    }

    fn assemble_breakdown(
        groups: Vec<BreakdownGroupRow>,
        journals: Vec<JournalRefRow>,
        total_journals: usize,
        top_n: usize,
        ref_limit: usize,
    ) -> ScopeBreakdown {
        let mut total = Decimal::from(0);
        for g in &groups {
            total += &g.amount;
        }
        let mut contributors = Vec::with_capacity(groups.len().min(top_n));
        let mut top_sum = Decimal::from(0);
        let mut remainder_count = 0usize;
        for (idx, g) in groups.into_iter().enumerate() {
            if idx < top_n {
                top_sum += &g.amount;
                contributors.push(BreakdownContributor {
                    id: g.id,
                    label: g.label,
                    detail: g.detail,
                    amount: g.amount,
                    count: g.journal_count as usize,
                });
            } else {
                remainder_count += 1;
            }
        }
        let remainder = total.clone() - top_sum;
        let refs = journals
            .into_iter()
            .take(ref_limit)
            .map(|r| JournalRef {
                id: r.journal_id,
                number: r.entry_number,
                date: r.entry_date,
            })
            .collect();
        ScopeBreakdown {
            total,
            contributors,
            remainder,
            remainder_count,
            count: total_journals,
            journals: refs,
        }
    }

    /// Single-snapshot breakdown of an account's activity in `[from, to]` by journal entry.
    pub async fn breakdown_account(
        ws: Uuid,
        account_id: Uuid,
        from: Date,
        to: Date,
        status: &str,
        top_n: usize,
        ref_limit: u32,
    ) -> laravel::Result<ScopeBreakdown> {
        if to < from {
            return Err(laravel::Error::msg("Report end date must be on or after start date"));
        }
        if status != "posted" && status != "draft" {
            return Err(laravel::Error::msg("Invalid journal status"));
        }
        let rows: Vec<AccountBreakdownRow> = db::query!(
            "SELECT jh.id AS journal_id,
                    jh.entry_number,
                    jh.entry_date,
                    jh.transaction_type,
                    jh.description,
                    a.account_type,
                    COALESCE(SUM(jl.debit), 0) AS debit,
                    COALESCE(SUM(jl.credit), 0) AS credit
             FROM journal_headers jh
             INNER JOIN journal_lines jl ON jl.journal_header_id = jh.id AND jl.workspace_id = {ws}
             INNER JOIN accounts a ON a.id = jl.account_id AND a.workspace_id = {ws}
             WHERE jh.workspace_id = {ws}
               AND jh.status = {status}
               AND jh.entry_date >= {from}
               AND jh.entry_date <= {to}
               AND jl.account_id = {account_id}
             GROUP BY jh.id, jh.entry_number, jh.entry_date, jh.transaction_type, jh.description, a.account_type
             ORDER BY ABS(SUM(jl.debit - jl.credit)) DESC, jh.entry_date DESC, jh.entry_number ASC, jh.id ASC"
        )
        .select_as()
        .await?;

        let total_journals = rows.len();
        let mut refs: Vec<JournalRefRow> = rows
            .iter()
            .map(|r| JournalRefRow {
                journal_id: r.journal_id,
                entry_number: r.entry_number.clone(),
                entry_date: r.entry_date,
            })
            .collect();
        refs.sort_by(|a, b| {
            b.entry_date
                .cmp(&a.entry_date)
                .then_with(|| a.entry_number.cmp(&b.entry_number))
                .then_with(|| a.journal_id.cmp(&b.journal_id))
        });
        let groups: Vec<BreakdownGroupRow> = rows
            .into_iter()
            .map(|r| {
                let amount = signed_balance(&r.account_type, &r.debit, &r.credit);
                BreakdownGroupRow {
                    id: r.journal_id,
                    label: [r.entry_number.as_deref().unwrap_or("Draft"), r.description.as_str()]
                        .into_iter()
                        .filter(|part| !part.is_empty())
                        .collect::<Vec<_>>()
                        .join(" · "),
                    detail: r.transaction_type,
                    amount,
                    journal_count: 1,
                }
            })
            .collect();
        Ok(Self::assemble_breakdown(
            groups,
            refs,
            total_journals,
            top_n,
            ref_limit as usize,
        ))
    }

    /// Single-snapshot breakdown of a category subtree's posted activity in `[from, to]` by account.
    pub async fn breakdown_category(
        ws: Uuid,
        category_id: Uuid,
        from: Date,
        to: Date,
        include_children: bool,
        top_n: usize,
        ref_limit: u32,
    ) -> laravel::Result<ScopeBreakdown> {
        if to < from {
            return Err(laravel::Error::msg("Report end date must be on or after start date"));
        }
        let rows: Vec<AccountLineRow> = db::query!(
            "WITH RECURSIVE scope AS (
                 SELECT id
                 FROM accounts
                 WHERE workspace_id = {ws}
                   AND id = {category_id}
                 UNION
                 SELECT a.id
                 FROM accounts a
                 INNER JOIN scope s ON a.parent_id = s.id
                 WHERE {include_children}
                   AND a.workspace_id = {ws}
             ),
             eligible_journals AS (
                 SELECT jh.id AS journal_id,
                        a.account_type
                 FROM journal_lines jl
                 INNER JOIN scope sc ON sc.id = jl.account_id
                 INNER JOIN journal_headers jh ON jh.id = jl.journal_header_id AND jh.workspace_id = {ws}
                 INNER JOIN accounts a ON a.id = jl.account_id AND a.workspace_id = {ws}
                 WHERE jl.workspace_id = {ws}
                   AND jh.status = 'posted'
                   AND jh.entry_date >= {from}
                   AND jh.entry_date <= {to}
                 GROUP BY jh.id, a.account_type
                 HAVING COALESCE(SUM(jl.debit), 0) <> COALESCE(SUM(jl.credit), 0)
             )
             SELECT a.id AS account_id,
                    a.account_number,
                    a.name AS account_name,
                    a.account_type,
                    jh.id AS journal_id,
                    jh.entry_number,
                    jh.entry_date,
                    SUM(CASE WHEN a.account_type IN ('asset', 'cost_of_revenue', 'expense', 'other_expense')
                             THEN jl.debit - jl.credit
                             ELSE jl.credit - jl.debit END) AS amount
             FROM journal_lines jl
             INNER JOIN scope sc ON sc.id = jl.account_id
             INNER JOIN journal_headers jh ON jh.id = jl.journal_header_id AND jh.workspace_id = {ws}
             INNER JOIN accounts a ON a.id = jl.account_id AND a.workspace_id = {ws}
             INNER JOIN eligible_journals ej ON ej.journal_id = jh.id AND ej.account_type = a.account_type
             WHERE jl.workspace_id = {ws}
               AND jh.status = 'posted'
               AND jh.entry_date >= {from}
               AND jh.entry_date <= {to}
             GROUP BY a.id, a.account_number, a.name, a.account_type, jh.id, jh.entry_number, jh.entry_date"
        )
        .select_as()
        .await?;

        Ok(Self::assemble_account_line_breakdown(rows, top_n, ref_limit as usize))
    }

    /// Single-snapshot breakdown of posted P&L net income in `[from, to]` by account.
    pub async fn breakdown_profit_and_loss(
        ws: Uuid,
        from: Date,
        to: Date,
        top_n: usize,
        ref_limit: u32,
    ) -> laravel::Result<ScopeBreakdown> {
        if to < from {
            return Err(laravel::Error::msg("Report end date must be on or after start date"));
        }
        let rows: Vec<AccountLineRow> = db::query!(
            "SELECT a.id AS account_id,
                    a.account_number,
                    a.name AS account_name,
                    a.account_type,
                    jh.id AS journal_id,
                    jh.entry_number,
                    jh.entry_date,
                    SUM(jl.credit - jl.debit) AS amount
             FROM journal_headers jh
             INNER JOIN journal_lines jl ON jl.journal_header_id = jh.id AND jl.workspace_id = {ws}
             INNER JOIN accounts a ON a.id = jl.account_id AND a.workspace_id = {ws}
             WHERE jh.workspace_id = {ws}
               AND jh.status = 'posted'
               AND jh.entry_date >= {from}
               AND jh.entry_date <= {to}
               AND a.account_type IN ('revenue', 'cost_of_revenue', 'expense', 'other_income', 'other_expense')
             GROUP BY a.id, a.account_number, a.name, a.account_type, jh.id, jh.entry_number, jh.entry_date"
        )
        .select_as()
        .await?;

        Ok(Self::assemble_account_line_breakdown(rows, top_n, ref_limit as usize))
    }

    fn assemble_account_line_breakdown(rows: Vec<AccountLineRow>, top_n: usize, ref_limit: usize) -> ScopeBreakdown {
        use std::collections::{BTreeMap, HashMap};

        let mut by_account: HashMap<Uuid, (String, String, Decimal, usize)> = HashMap::new();
        let mut distinct_journals: BTreeMap<(std::cmp::Reverse<Date>, String, Uuid), JournalRefRow> = BTreeMap::new();

        for row in rows {
            distinct_journals
                .entry((
                    std::cmp::Reverse(row.entry_date),
                    row.entry_number.clone(),
                    row.journal_id,
                ))
                .or_insert(JournalRefRow {
                    journal_id: row.journal_id,
                    entry_number: Some(row.entry_number),
                    entry_date: row.entry_date,
                });
            let entry = by_account.entry(row.account_id).or_insert_with(|| {
                (
                    format!("{} {}", row.account_number, row.account_name),
                    row.account_type,
                    Decimal::from(0),
                    0,
                )
            });
            entry.2 += &row.amount;
            entry.3 += 1;
        }

        let mut groups: Vec<BreakdownGroupRow> = by_account
            .into_iter()
            .filter(|(_, (_, _, amt, _))| *amt != Decimal::from(0))
            .map(|(id, (label, detail, amount, journal_count))| BreakdownGroupRow {
                id,
                label,
                detail,
                amount,
                journal_count: journal_count as i64,
            })
            .collect();
        groups.sort_by(|a, b| {
            b.amount
                .abs()
                .cmp(&a.amount.abs())
                .then_with(|| a.label.cmp(&b.label))
                .then_with(|| a.id.cmp(&b.id))
        });

        let total_journals = distinct_journals.len();
        let refs: Vec<JournalRefRow> = distinct_journals.into_values().collect();
        Self::assemble_breakdown(groups, refs, total_journals, top_n, ref_limit)
    }

    /// Single-snapshot comparison of an account across `[from, to]` and `[prev_from, prev_to]`.
    #[allow(clippy::too_many_arguments)]
    pub async fn compare_account(
        ws: Uuid,
        account: Uuid,
        from: Date,
        to: Date,
        prev_from: Date,
        prev_to: Date,
        status: &str,
        cur_limit: u32,
        prev_limit: u32,
    ) -> laravel::Result<(AccountActivity, AccountActivity)> {
        #[derive(FromRow)]
        struct Row {
            account_type: String,
            cur_opening_debit: Decimal,
            cur_opening_credit: Decimal,
            cur_closing_debit: Decimal,
            cur_closing_credit: Decimal,
            cur_debit: Decimal,
            cur_credit: Decimal,
            cur_count: i64,
            prev_opening_debit: Decimal,
            prev_opening_credit: Decimal,
            prev_closing_debit: Decimal,
            prev_closing_credit: Decimal,
            prev_debit: Decimal,
            prev_credit: Decimal,
            prev_count: i64,
            bucket: Option<String>,
            journal_id: Option<Uuid>,
            entry_number: Option<String>,
            entry_date: Option<Date>,
        }
        let max_to = to.max(prev_to);
        let cur_lim = i64::from(cur_limit.max(1));
        let prev_lim = i64::from(prev_limit.max(1));
        let rows: Vec<Row> = db::query!(
            "WITH journals AS (
                SELECT h.id, h.entry_number, h.entry_date, h.status, SUM(l.debit) AS debit, SUM(l.credit) AS credit
                FROM journal_lines l
                JOIN journal_headers h ON h.id = l.journal_header_id
                WHERE l.workspace_id = {ws} AND h.workspace_id = {ws} AND l.account_id = {account}
                  AND h.entry_date <= {max_to}
                  AND (h.status = 'posted'
                       OR (h.status = {status}
                           AND ((h.entry_date >= {from} AND h.entry_date <= {to})
                             OR (h.entry_date >= {prev_from} AND h.entry_date <= {prev_to}))))
                GROUP BY h.id
            ), totals AS (
                SELECT
                    COALESCE(SUM(debit) FILTER (WHERE status = 'posted' AND entry_date < {from}), 0) AS cur_opening_debit,
                    COALESCE(SUM(credit) FILTER (WHERE status = 'posted' AND entry_date < {from}), 0) AS cur_opening_credit,
                    COALESCE(SUM(debit) FILTER (WHERE status = 'posted' AND entry_date <= {to}), 0) AS cur_closing_debit,
                    COALESCE(SUM(credit) FILTER (WHERE status = 'posted' AND entry_date <= {to}), 0) AS cur_closing_credit,
                    COALESCE(SUM(debit) FILTER (WHERE status = {status} AND entry_date >= {from} AND entry_date <= {to}), 0) AS cur_debit,
                    COALESCE(SUM(credit) FILTER (WHERE status = {status} AND entry_date >= {from} AND entry_date <= {to}), 0) AS cur_credit,
                    COUNT(*) FILTER (WHERE status = {status} AND entry_date >= {from} AND entry_date <= {to}) AS cur_count,
                    COALESCE(SUM(debit) FILTER (WHERE status = 'posted' AND entry_date < {prev_from}), 0) AS prev_opening_debit,
                    COALESCE(SUM(credit) FILTER (WHERE status = 'posted' AND entry_date < {prev_from}), 0) AS prev_opening_credit,
                    COALESCE(SUM(debit) FILTER (WHERE status = 'posted' AND entry_date <= {prev_to}), 0) AS prev_closing_debit,
                    COALESCE(SUM(credit) FILTER (WHERE status = 'posted' AND entry_date <= {prev_to}), 0) AS prev_closing_credit,
                    COALESCE(SUM(debit) FILTER (WHERE status = {status} AND entry_date >= {prev_from} AND entry_date <= {prev_to}), 0) AS prev_debit,
                    COALESCE(SUM(credit) FILTER (WHERE status = {status} AND entry_date >= {prev_from} AND entry_date <= {prev_to}), 0) AS prev_credit,
                    COUNT(*) FILTER (WHERE status = {status} AND entry_date >= {prev_from} AND entry_date <= {prev_to}) AS prev_count
                FROM journals
            ), cur_refs AS (
                SELECT 'cur'::text AS bucket, id AS journal_id, entry_number, entry_date
                FROM journals
                WHERE status = {status} AND entry_date >= {from} AND entry_date <= {to}
                ORDER BY entry_date DESC, id DESC
                LIMIT {cur_lim}
            ), prev_refs AS (
                SELECT 'prev'::text AS bucket, id AS journal_id, entry_number, entry_date
                FROM journals
                WHERE status = {status} AND entry_date >= {prev_from} AND entry_date <= {prev_to}
                ORDER BY entry_date DESC, id DESC
                LIMIT {prev_lim}
            ), refs AS (
                SELECT * FROM cur_refs
                UNION ALL
                SELECT * FROM prev_refs
            )
            SELECT a.account_type, t.*, r.bucket, r.journal_id, r.entry_number, r.entry_date
            FROM accounts a
            CROSS JOIN totals t
            LEFT JOIN refs r ON true
            WHERE a.workspace_id = {ws} AND a.id = {account}
            ORDER BY r.bucket ASC, r.entry_date DESC, r.journal_id DESC"
        )
        .select_as()
        .await?;

        let Some(first) = rows.first() else {
            laravel::abort!(403, "Account unavailable")
        };
        let account_type = first.account_type.clone();
        let signed = |d: &Decimal, c: &Decimal| signed_balance(&account_type, d, c);
        let mut cur_journals = Vec::new();
        let mut prev_journals = Vec::new();
        for r in &rows {
            if let (Some(bucket), Some(id), Some(date)) = (&r.bucket, r.journal_id, r.entry_date) {
                let jr = JournalRef {
                    id,
                    number: r.entry_number.clone(),
                    date,
                };
                if bucket == "cur" && cur_journals.len() < cur_limit as usize {
                    cur_journals.push(jr);
                } else if bucket == "prev" && prev_journals.len() < prev_limit as usize {
                    prev_journals.push(jr);
                }
            }
        }
        Ok((
            AccountActivity {
                opening: signed(&first.cur_opening_debit, &first.cur_opening_credit),
                closing: signed(&first.cur_closing_debit, &first.cur_closing_credit),
                net: signed(&first.cur_debit, &first.cur_credit),
                debit: first.cur_debit.clone(),
                credit: first.cur_credit.clone(),
                count: first.cur_count as usize,
                journals: cur_journals,
            },
            AccountActivity {
                opening: signed(&first.prev_opening_debit, &first.prev_opening_credit),
                closing: signed(&first.prev_closing_debit, &first.prev_closing_credit),
                net: signed(&first.prev_debit, &first.prev_credit),
                debit: first.prev_debit.clone(),
                credit: first.prev_credit.clone(),
                count: first.prev_count as usize,
                journals: prev_journals,
            },
        ))
    }

    /// Single-snapshot comparison of a category subtree across `[from, to]` and `[prev_from, prev_to]`,
    /// using the same posted-only and sign rules as `CategoryActivityService::summary_with_refs`.
    #[allow(clippy::too_many_arguments, clippy::type_complexity)]
    pub async fn compare_category(
        ws: Uuid,
        category_id: Uuid,
        from: Date,
        to: Date,
        prev_from: Date,
        prev_to: Date,
        include_children: bool,
        cur_limit: usize,
        prev_limit: usize,
    ) -> laravel::Result<((Decimal, usize, Vec<JournalRef>), (Decimal, usize, Vec<JournalRef>))> {
        #[derive(FromRow)]
        struct Row {
            entry_date: Date,
            journal_id: Uuid,
            entry_number: String,
            account_type: String,
            total_debit: Decimal,
            total_credit: Decimal,
        }
        let rows: Vec<Row> = db::query!(
            "WITH RECURSIVE scope AS (
                 SELECT id
                 FROM accounts
                 WHERE workspace_id = {ws} AND id = {category_id}
                 UNION
                 SELECT a.id
                 FROM accounts a
                 INNER JOIN scope s ON a.parent_id = s.id
                 WHERE {include_children} AND a.workspace_id = {ws}
             )
             SELECT jh.entry_date,
                    jh.id AS journal_id,
                    jh.entry_number,
                    a.account_type,
                    COALESCE(SUM(jl.debit), 0) AS total_debit,
                    COALESCE(SUM(jl.credit), 0) AS total_credit
             FROM journal_lines jl
             INNER JOIN scope sc ON sc.id = jl.account_id
             INNER JOIN journal_headers jh ON jh.id = jl.journal_header_id
             INNER JOIN accounts a ON a.id = jl.account_id
             WHERE jh.workspace_id = {ws}
               AND jl.workspace_id = {ws}
               AND jh.status = 'posted'
               AND ((jh.entry_date >= {from} AND jh.entry_date <= {to})
                 OR (jh.entry_date >= {prev_from} AND jh.entry_date <= {prev_to}))
             GROUP BY jh.entry_date, jh.id, jh.entry_number, a.account_type
             ORDER BY jh.entry_date DESC, jh.id DESC"
        )
        .select_as()
        .await?;

        let mut cur_net = Decimal::from(0);
        let mut prev_net = Decimal::from(0);
        let mut cur_ids = std::collections::HashSet::new();
        let mut prev_ids = std::collections::HashSet::new();
        let mut cur_refs = Vec::new();
        let mut prev_refs = Vec::new();
        for row in rows {
            let signed = signed_balance(&row.account_type, &row.total_debit, &row.total_credit);
            if signed == Decimal::from(0) {
                continue;
            }
            if row.entry_date >= from && row.entry_date <= to {
                cur_net += &signed;
                if cur_ids.insert(row.journal_id) && cur_refs.len() < cur_limit {
                    cur_refs.push(JournalRef {
                        id: row.journal_id,
                        number: Some(row.entry_number.clone()),
                        date: row.entry_date,
                    });
                }
            }
            if row.entry_date >= prev_from && row.entry_date <= prev_to {
                prev_net += &signed;
                if prev_ids.insert(row.journal_id) && prev_refs.len() < prev_limit {
                    prev_refs.push(JournalRef {
                        id: row.journal_id,
                        number: Some(row.entry_number),
                        date: row.entry_date,
                    });
                }
            }
        }
        Ok((
            (cur_net, cur_ids.len(), cur_refs),
            (prev_net, prev_ids.len(), prev_refs),
        ))
    }

    /// Single-snapshot comparison of posted P&L across `[from, to]` and `[prev_from, prev_to]`.
    #[allow(clippy::too_many_arguments, clippy::type_complexity)]
    pub async fn compare_profit_and_loss(
        ws: Uuid,
        from: Date,
        to: Date,
        prev_from: Date,
        prev_to: Date,
        cur_limit: usize,
        prev_limit: usize,
    ) -> laravel::Result<(
        (PnlPeriodSummary, usize, Vec<JournalRef>),
        (PnlPeriodSummary, usize, Vec<JournalRef>),
    )> {
        #[derive(FromRow)]
        struct Row {
            entry_date: Date,
            journal_id: Uuid,
            entry_number: String,
            account_type: String,
            total_debit: Decimal,
            total_credit: Decimal,
        }
        let rows: Vec<Row> = db::query!(
            "SELECT jh.entry_date,
                    jh.id AS journal_id,
                    jh.entry_number,
                    a.account_type,
                    COALESCE(SUM(jl.debit), 0) AS total_debit,
                    COALESCE(SUM(jl.credit), 0) AS total_credit
             FROM journal_headers jh
             INNER JOIN journal_lines jl ON jl.journal_header_id = jh.id AND jl.workspace_id = {ws}
             INNER JOIN accounts a ON a.id = jl.account_id AND a.workspace_id = {ws}
             WHERE jh.workspace_id = {ws}
               AND jh.status = 'posted'
               AND a.account_type IN ('revenue', 'cost_of_revenue', 'expense', 'other_income', 'other_expense')
               AND ((jh.entry_date >= {from} AND jh.entry_date <= {to})
                 OR (jh.entry_date >= {prev_from} AND jh.entry_date <= {prev_to}))
             GROUP BY jh.entry_date, jh.id, jh.entry_number, a.account_type
             ORDER BY jh.entry_date DESC, jh.id DESC"
        )
        .select_as()
        .await?;

        let mut cur = PnlPeriodSummary::default();
        let mut prev = PnlPeriodSummary::default();
        let mut cur_ids = std::collections::HashSet::new();
        let mut prev_ids = std::collections::HashSet::new();
        let mut cur_refs = Vec::new();
        let mut prev_refs = Vec::new();
        let accumulate = |sum: &mut PnlPeriodSummary, account_type: &str, d: &Decimal, c: &Decimal| match account_type {
            "revenue" => sum.revenue += c.clone() - d.clone(),
            "cost_of_revenue" => sum.cost_of_revenue += d.clone() - c.clone(),
            "expense" => sum.expenses += d.clone() - c.clone(),
            "other_income" => sum.other_income += c.clone() - d.clone(),
            "other_expense" => sum.other_expenses += d.clone() - c.clone(),
            _ => {}
        };
        for row in rows {
            if row.entry_date >= from && row.entry_date <= to {
                accumulate(&mut cur, &row.account_type, &row.total_debit, &row.total_credit);
                if cur_ids.insert(row.journal_id) && cur_refs.len() < cur_limit {
                    cur_refs.push(JournalRef {
                        id: row.journal_id,
                        number: Some(row.entry_number.clone()),
                        date: row.entry_date,
                    });
                }
            }
            if row.entry_date >= prev_from && row.entry_date <= prev_to {
                accumulate(&mut prev, &row.account_type, &row.total_debit, &row.total_credit);
                if prev_ids.insert(row.journal_id) && prev_refs.len() < prev_limit {
                    prev_refs.push(JournalRef {
                        id: row.journal_id,
                        number: Some(row.entry_number),
                        date: row.entry_date,
                    });
                }
            }
        }
        cur.finish();
        prev.finish();
        Ok(((cur, cur_ids.len(), cur_refs), (prev, prev_ids.len(), prev_refs)))
    }
}

#[derive(Debug, Clone, Default)]
pub struct PnlPeriodSummary {
    pub revenue: Decimal,
    pub cost_of_revenue: Decimal,
    pub gross_profit: Decimal,
    pub expenses: Decimal,
    pub operating_income: Decimal,
    pub other_income: Decimal,
    pub other_expenses: Decimal,
    pub net_income: Decimal,
}

impl PnlPeriodSummary {
    fn finish(&mut self) {
        self.gross_profit = self.revenue.clone() - self.cost_of_revenue.clone();
        self.operating_income = self.gross_profit.clone() - self.expenses.clone();
        self.net_income = self.operating_income.clone() + self.other_income.clone() - self.other_expenses.clone();
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct BreakdownContributor {
    pub id: Uuid,
    pub label: String,
    pub detail: String,
    pub amount: Decimal,
    pub count: usize,
}

#[derive(Debug, Clone)]
pub struct ScopeBreakdown {
    pub total: Decimal,
    pub contributors: Vec<BreakdownContributor>,
    pub remainder: Decimal,
    pub remainder_count: usize,
    pub count: usize,
    pub journals: Vec<JournalRef>,
}

#[derive(Debug, Clone)]
struct BreakdownGroupRow {
    id: Uuid,
    label: String,
    detail: String,
    amount: Decimal,
    journal_count: i64,
}

#[derive(Debug, Clone, FromRow)]
struct AccountBreakdownRow {
    journal_id: Uuid,
    entry_number: Option<String>,
    entry_date: Date,
    transaction_type: String,
    description: String,
    account_type: String,
    debit: Decimal,
    credit: Decimal,
}

#[derive(Debug, Clone, FromRow)]
struct AccountLineRow {
    account_id: Uuid,
    account_number: String,
    account_name: String,
    account_type: String,
    journal_id: Uuid,
    entry_number: String,
    entry_date: Date,
    amount: Decimal,
}

#[derive(Debug, Clone)]
struct JournalRefRow {
    journal_id: Uuid,
    entry_number: Option<String>,
    entry_date: Date,
}

#[derive(Debug, Clone, FromRow)]
struct LargestJournalRow {
    journal_id: Uuid,
    entry_number: String,
    entry_date: Date,
    transaction_type: String,
    description: String,
    amount: Decimal,
    #[db(json)]
    account_types: Vec<String>,
    tie_count: i64,
}
