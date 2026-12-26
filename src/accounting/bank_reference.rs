use std::collections::{BTreeSet, HashMap};

use laravel::db::{self, FromRow};
use laravel::numeric::Decimal;
use laravel::str::Uuid;
use laravel::time::civil::Date;
use serde::Serialize;

use crate::accounting::is_cash_account;

/// Canonicalizes a bank reference for identity comparisons: trim, retain ASCII
/// alphanumeric characters only, and lowercase. Punctuation, separators, spaces,
/// and non-ASCII characters never affect identity.
pub fn normalize_bank_reference(raw: &str) -> String {
    raw.trim()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

/// Returns the canonical reference only when it is specific enough to identify
/// one bank transaction. The conservative boundary is intentionally strict: at
/// least six canonical characters, at least one digit, no generic placeholders
/// or generic word plus serial number, no trivial repetition/sequence, and no
/// check-number-like `chk/check/cheque` form. Numeric-only references must also
/// be at least eight digits, retain at least six digits after leading zeroes,
/// contain at least four distinct digits, and not become a monotone sequence
/// after leading zeroes are removed. Uncertain references are weak and therefore
/// never hard-dedupe.
pub fn strong_bank_reference(raw: &str) -> Option<String> {
    let normalized = normalize_bank_reference(raw);
    if normalized.len() < 6 || !normalized.bytes().any(|b| b.is_ascii_digit()) {
        return None;
    }

    const GENERIC: &[&str] = &[
        "payment",
        "receipt",
        "none",
        "null",
        "na",
        "test",
        "deposit",
        "withdrawal",
        "transfer",
        "ref",
        "reference",
    ];
    if GENERIC.contains(&normalized.as_str())
        || GENERIC.iter().any(|prefix| {
            normalized
                .strip_prefix(prefix)
                .is_some_and(|rest| !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit()))
        })
    {
        return None;
    }

    for prefix in ["check", "cheque", "chk"] {
        if let Some(rest) = normalized.strip_prefix(prefix)
            && !rest.is_empty()
            && rest.bytes().all(|b| b.is_ascii_digit())
        {
            return None;
        }
    }

    let bytes = normalized.as_bytes();
    if bytes.iter().all(|b| *b == bytes[0]) {
        return None;
    }

    let repeated_unit = (1..=bytes.len() / 2).any(|unit_len| {
        bytes.len().is_multiple_of(unit_len) && bytes.chunks(unit_len).all(|chunk| chunk == &bytes[..unit_len])
    });
    if repeated_unit {
        return None;
    }

    if is_monotone_sequence(bytes) {
        return None;
    }

    if bytes.iter().all(|b| b.is_ascii_digit()) {
        let significant = normalized.trim_start_matches('0');
        let distinct_digits = bytes.iter().collect::<std::collections::BTreeSet<_>>().len();
        if bytes.len() < 8
            || significant.len() < 6
            || distinct_digits < 4
            || is_monotone_sequence(significant.as_bytes())
        {
            return None;
        }
    }

    Some(normalized)
}

fn is_monotone_sequence(bytes: &[u8]) -> bool {
    bytes.len() >= 4
        && bytes.windows(2).all(|pair| {
            let diff = pair[1] as i16 - pair[0] as i16;
            diff == 1 || diff == -1
        })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BankReferenceExisting {
    pub journal_id: Uuid,
    pub entry_number: Option<String>,
    pub status: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BankReferenceMatch {
    None,
    Duplicate(BankReferenceExisting),
    Conflict {
        existing: BankReferenceExisting,
        mismatched_fields: Vec<&'static str>,
    },
}

/// An entry already in the books that a file row or a file entry may repeat.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PossibleDuplicate {
    pub journal_id: Uuid,
    pub entry_number: Option<String>,
    pub status: String,
    pub description: String,
}

/// One file row to compare. `signed_amount` is positive when money comes in.
#[derive(Debug, Clone)]
pub struct RepeatCandidate {
    pub entry_date: Date,
    pub signed_amount: Decimal,
    pub description: String,
    pub reference: Option<String>,
}

#[derive(Debug, FromRow)]
struct ExistingBankEntryRow {
    id: Uuid,
    entry_number: Option<String>,
    status: String,
    entry_date: Date,
    description: String,
    reference: Option<String>,
    signed_amount: Decimal,
}

/// Pairs each file row with at most one entry of the same date and amount in the bank account, so three equal rows
/// against two existing entries give two warnings. The same strong reference pairs first, then the same description.
/// Two different strong references are two transactions. An entry counts once, with its net amount on the account.
pub async fn find_possible_duplicates(
    workspace_id: Uuid,
    bank_account_id: Uuid,
    rows: &[Option<RepeatCandidate>],
) -> laravel::Result<Vec<Option<PossibleDuplicate>>> {
    find_possible_duplicates_except(workspace_id, bank_account_id, rows, &BTreeSet::new()).await
}

/// [`find_possible_duplicates`] without the entries in `own_journal_ids`.
pub async fn find_possible_duplicates_except(
    workspace_id: Uuid,
    bank_account_id: Uuid,
    rows: &[Option<RepeatCandidate>],
    own_journal_ids: &BTreeSet<Uuid>,
) -> laravel::Result<Vec<Option<PossibleDuplicate>>> {
    let mut found = vec![None; rows.len()];
    let dates: BTreeSet<Date> = rows.iter().flatten().map(|row| row.entry_date).collect();
    if dates.is_empty() {
        return Ok(found);
    }
    let dates_csv = dates.iter().map(Date::to_string).collect::<Vec<_>>().join(",");
    let entries: Vec<ExistingBankEntryRow> = db::query!(
        "SELECT jh.id, jh.entry_number, jh.status, jh.entry_date, jh.description, jh.reference,
                SUM(CASE WHEN jl.currency_code = a.currency_code AND jl.foreign_debit + jl.foreign_credit > 0
                         THEN jl.foreign_debit - jl.foreign_credit
                         ELSE jl.debit - jl.credit END) AS signed_amount
         FROM journal_lines jl
         INNER JOIN journal_headers jh ON jh.id = jl.journal_header_id
         INNER JOIN accounts a ON a.id = jl.account_id
         WHERE jl.workspace_id = {workspace_id}
           AND jl.account_id = {bank_account_id}
           AND jh.status <> 'void'
           AND jh.reversed_by_journal_id IS NULL
           AND jh.reverses_journal_id IS NULL
           AND jh.entry_date = ANY(string_to_array({dates_csv}, ',')::date[])
         GROUP BY jh.id
         ORDER BY jh.entry_date ASC, jh.created_at ASC, jh.entry_number ASC, jh.id ASC"
    )
    .select_as()
    .await?;

    let mut open: HashMap<(Date, Decimal), Vec<ExistingBankEntryRow>> = HashMap::new();
    for entry in entries.into_iter().filter(|entry| !own_journal_ids.contains(&entry.id)) {
        open.entry((entry.entry_date, entry.signed_amount.normalized()))
            .or_default()
            .push(entry);
    }
    for pass in [Pairing::Reference, Pairing::Description, Pairing::Amount] {
        for (row, slot) in rows.iter().zip(&mut found) {
            let (Some(row), None) = (row, &slot) else { continue };
            let Some(entries) = open.get_mut(&(row.entry_date, row.signed_amount.normalized())) else {
                continue;
            };
            let row_reference = row.reference.as_deref().and_then(strong_bank_reference);
            let pair = entries.iter().position(|entry| {
                let entry_reference = entry.reference.as_deref().and_then(strong_bank_reference);
                match (&row_reference, &entry_reference) {
                    (Some(a), Some(b)) => a == b,
                    _ => match pass {
                        Pairing::Reference => false,
                        Pairing::Description => same_text(&row.description, &entry.description),
                        Pairing::Amount => true,
                    },
                }
            });
            if let Some(index) = pair {
                let entry = entries.remove(index);
                *slot = Some(PossibleDuplicate {
                    journal_id: entry.id,
                    entry_number: entry.entry_number,
                    status: entry.status,
                    description: entry.description,
                });
            }
        }
    }
    Ok(found)
}

/// An entry of a journal file to compare with the books.
#[derive(Debug, Clone)]
pub struct JournalRepeatCandidate {
    pub reference: String,
    pub entry_date: Date,
    pub total: Decimal,
}

#[derive(Debug, FromRow)]
struct ExistingJournalRow {
    id: Uuid,
    entry_number: Option<String>,
    status: String,
    entry_date: Date,
    description: String,
    reference: String,
    total: Decimal,
}

/// Finds for each file entry an active entry with the same reference, date and total.
pub async fn find_possible_journal_duplicates(
    workspace_id: Uuid,
    entries: &[Option<JournalRepeatCandidate>],
) -> laravel::Result<Vec<Option<PossibleDuplicate>>> {
    let dates: BTreeSet<Date> = entries.iter().flatten().map(|entry| entry.entry_date).collect();
    if dates.is_empty() {
        return Ok(vec![None; entries.len()]);
    }
    let dates_csv = dates.iter().map(Date::to_string).collect::<Vec<_>>().join(",");
    let references: BTreeSet<&str> = entries.iter().flatten().map(|entry| entry.reference.trim()).collect();
    let references = serde_json::to_string(&references)?;
    // The characters that `trim` removes; BTRIM alone removes only the plain space.
    let blanks: String = ('\t'..='\u{3000}').filter(|c| c.is_whitespace()).collect();
    let existing: Vec<ExistingJournalRow> = db::query!(
        "SELECT jh.id, jh.entry_number, jh.status, jh.entry_date, jh.description, jh.reference,
                SUM(jl.debit) AS total
         FROM journal_headers jh
         INNER JOIN journal_lines jl ON jl.journal_header_id = jh.id
         WHERE jh.workspace_id = {workspace_id}
           AND jh.status <> 'void'
           AND jh.reversed_by_journal_id IS NULL
           AND jh.reverses_journal_id IS NULL
           AND BTRIM(jh.reference, {blanks}) IN (SELECT jsonb_array_elements_text({references}::jsonb))
           AND jh.entry_date = ANY(string_to_array({dates_csv}, ',')::date[])
         GROUP BY jh.id
         ORDER BY jh.created_at ASC, jh.entry_number ASC, jh.id ASC"
    )
    .select_as()
    .await?;

    let mut by_identity = HashMap::new();
    for entry in &existing {
        by_identity
            .entry((entry.reference.trim(), entry.entry_date, entry.total.normalized()))
            .or_insert(entry);
    }
    Ok(entries
        .iter()
        .map(|entry| {
            let entry = entry.as_ref()?;
            let found = by_identity.get(&(entry.reference.trim(), entry.entry_date, entry.total.normalized()))?;
            Some(PossibleDuplicate {
                journal_id: found.id,
                entry_number: found.entry_number.clone(),
                status: found.status.clone(),
                description: found.description.clone(),
            })
        })
        .collect())
}

#[derive(Clone, Copy)]
enum Pairing {
    Reference,
    Description,
    Amount,
}

fn same_text(a: &str, b: &str) -> bool {
    a.split_whitespace()
        .map(str::to_lowercase)
        .eq(b.split_whitespace().map(str::to_lowercase))
}

#[derive(Debug, FromRow)]
struct ReferenceHeaderRow {
    id: Uuid,
    entry_number: Option<String>,
    entry_date: Date,
    transaction_type: String,
    status: String,
    reference: String,
}

#[derive(Debug, FromRow)]
struct BankLineRow {
    journal_header_id: Uuid,
    account_id: Uuid,
    debit: Decimal,
    credit: Decimal,
    account_type: String,
    subtype: Option<String>,
    is_financial_account: bool,
}

/// One bank row to compare by its strong canonical reference. `amount` has no sign.
#[derive(Debug, Clone)]
pub struct BankReferenceCandidate {
    pub entry_date: Date,
    pub amount: Decimal,
    pub is_inflow: bool,
    pub strong_reference: String,
}

impl BankReferenceCandidate {
    /// What differs from another bank row or entry of the same account.
    pub fn mismatched_fields(&self, entry_date: Date, amount: &Decimal, is_inflow: bool) -> Vec<&'static str> {
        [
            ("amount", self.amount != *amount),
            ("date", self.entry_date != entry_date),
            ("direction", self.is_inflow != is_inflow),
        ]
        .into_iter()
        .filter_map(|(field, differs)| differs.then_some(field))
        .collect()
    }
}

/// [`find_bank_reference_matches`] for one row.
pub async fn find_bank_reference_match(
    workspace_id: Uuid,
    bank_account_id: Uuid,
    entry_date: Date,
    amount: Decimal,
    is_inflow: bool,
    strong_reference: &str,
) -> laravel::Result<BankReferenceMatch> {
    let candidate = BankReferenceCandidate {
        entry_date,
        amount,
        is_inflow,
        strong_reference: strong_reference.to_string(),
    };
    let found = find_bank_reference_matches(workspace_id, bank_account_id, &[Some(candidate)]).await?;
    Ok(found.into_iter().next().unwrap_or(BankReferenceMatch::None))
}

/// Finds for each row an active non-void journal carrying the same strong canonical bank
/// reference. Reversed originals and reversal entries are not active economic
/// representations; replacement journals remain eligible. The SQL normalization
/// expression is only a candidate filter; canonical normalization and strong/weak
/// classification remain owned by Rust.
pub async fn find_bank_reference_matches(
    workspace_id: Uuid,
    bank_account_id: Uuid,
    rows: &[Option<BankReferenceCandidate>],
) -> laravel::Result<Vec<BankReferenceMatch>> {
    let references: BTreeSet<&str> = rows.iter().flatten().map(|row| row.strong_reference.as_str()).collect();
    if references.is_empty() {
        return Ok(vec![BankReferenceMatch::None; rows.len()]);
    }
    let references = serde_json::to_string(&references)?;
    let headers: Vec<ReferenceHeaderRow> = db::query!(
        "SELECT id, entry_number, entry_date, transaction_type, status, reference
         FROM journal_headers
         WHERE workspace_id = {workspace_id}
           AND status <> 'void'
           AND reversed_by_journal_id IS NULL
           AND reverses_journal_id IS NULL
           AND reference IS NOT NULL
           AND lower(regexp_replace(reference, '[^A-Za-z0-9]', '', 'g'))
               IN (SELECT jsonb_array_elements_text({references}::jsonb))
         ORDER BY created_at ASC, entry_number ASC, id ASC"
    )
    .select_as()
    .await?;

    let mut lines: HashMap<Uuid, Vec<BankLineRow>> = HashMap::new();
    if !headers.is_empty() {
        let header_ids: Vec<Uuid> = headers.iter().map(|header| header.id).collect();
        let found: Vec<BankLineRow> = db::query!(
            "SELECT jl.journal_header_id, jl.account_id, jl.debit, jl.credit, a.account_type, a.subtype,
                    EXISTS (
                        SELECT 1 FROM financial_accounts fa
                        WHERE fa.workspace_id = jl.workspace_id AND fa.account_id = jl.account_id
                    ) AS is_financial_account
             FROM journal_lines jl
             INNER JOIN accounts a ON a.id = jl.account_id AND a.workspace_id = jl.workspace_id
             WHERE jl.workspace_id = {workspace_id}
               AND jl.journal_header_id IN ({...header_ids})
             ORDER BY jl.line_number ASC"
        )
        .select_as()
        .await?;
        for line in found {
            lines.entry(line.journal_header_id).or_default().push(line);
        }
    }

    let mut by_reference: HashMap<String, Vec<&ReferenceHeaderRow>> = HashMap::new();
    for header in &headers {
        by_reference
            .entry(normalize_bank_reference(&header.reference))
            .or_default()
            .push(header);
    }
    Ok(rows
        .iter()
        .map(|row| {
            let Some(row) = row else {
                return BankReferenceMatch::None;
            };
            let headers = by_reference.get(&row.strong_reference).map_or(&[][..], Vec::as_slice);
            match_reference(bank_account_id, row, headers, &lines)
        })
        .collect())
}

fn match_reference(
    bank_account_id: Uuid,
    row: &BankReferenceCandidate,
    headers: &[&ReferenceHeaderRow],
    lines: &HashMap<Uuid, Vec<BankLineRow>>,
) -> BankReferenceMatch {
    let mut first_conflict = None;

    for header in headers {
        let lines = lines.get(&header.id).map_or(&[][..], Vec::as_slice);
        let existing = BankReferenceExisting {
            journal_id: header.id,
            entry_number: header.entry_number.clone(),
            status: header.status.clone(),
        };
        let bank_lines: Vec<&BankLineRow> = lines.iter().filter(|line| line.account_id == bank_account_id).collect();

        let looks_like_bank_transaction = matches!(header.transaction_type.as_str(), "pay_in" | "pay_out" | "transfer")
            || lines
                .iter()
                .any(|line| line.is_financial_account || is_cash_account(&line.account_type, line.subtype.as_deref()));
        if bank_lines.is_empty() && !looks_like_bank_transaction {
            continue;
        }

        let mismatched_fields = if let [line] = bank_lines.as_slice() {
            let is_inflow = line.debit > Decimal::from(0);
            let amount = if is_inflow { &line.debit } else { &line.credit };
            row.mismatched_fields(header.entry_date, amount, is_inflow)
        } else {
            vec!["account"]
        };

        if mismatched_fields.is_empty() {
            return BankReferenceMatch::Duplicate(existing);
        }
        if first_conflict.is_none() {
            first_conflict = Some(BankReferenceMatch::Conflict {
                existing,
                mismatched_fields,
            });
        }
    }

    first_conflict.unwrap_or(BankReferenceMatch::None)
}
