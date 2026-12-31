//! The bridge from what a card saved to the journal.

use laravel::db;
use laravel::str::{self, Uuid};
use laravel::time::civil::Date;

use crate::accounting::journal::{DoorEntryInput, DoorLine};
use crate::accounting::{JournalService, MONEY_SCALE, date_in_timezone};
use crate::migration::write_authority::assert_operational_write_allowed;

/// The thing that a card saved, such as a cost.
pub(crate) struct Record<'a> {
    pub kind: &'a str,
    pub id: Uuid,
    pub day: Date,
    /// The description of its entries.
    pub words: &'a str,
}

/// One part of a record, such as its sales, and what the books show for it. The lines are balanced.
pub(crate) struct Part {
    pub name: String,
    pub lines: Vec<DoorLine>,
}

#[derive(db::FromRow)]
struct BookedLine {
    part: String,
    journal_id: Uuid,
    /// The entry neither takes back another one nor was taken back.
    stands: bool,
    account_id: Uuid,
    party_id: Option<Uuid>,
    tax_code_id: Option<Uuid>,
    location_id: Option<Uuid>,
    amount: laravel::numeric::Decimal,
}

#[derive(db::FromRow)]
struct Books {
    functional_currency: String,
    timezone: String,
    books_closed_through: Option<Date>,
}

/// Makes the books show exactly `parts` for this version of the record, and returns the entries that it posted. Each
/// part gets one entry with only the difference, or none. A part that is not in `parts` goes back to nothing.
///
/// In a closed month the entry is written today and keeps the day of the record for tax. The caller holds the record,
/// so that no other save of it runs, and writes the receipt `receipt_id` in the same transaction.
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "the door calls it once it has an action that books")
)]
pub(crate) async fn show(
    workspace_id: Uuid,
    actor_user_id: i64,
    receipt_id: Uuid,
    record: &Record<'_>,
    version: i32,
    mut parts: Vec<Part>,
) -> laravel::Result<Vec<Uuid>> {
    assert_operational_write_allowed(workspace_id).await?;
    let books: Books = db::query!(
        "SELECT functional_currency, timezone, books_closed_through FROM workspaces WHERE id = {workspace_id} FOR SHARE"
    )
    .select_one_as()
    .await?
    .ok_or_else(|| laravel::Error::msg("Workspace not found"))?;
    let entry_date = if books.books_closed_through.is_some_and(|closed| record.day <= closed) {
        date_in_timezone(laravel::now().timestamp(), &books.timezone)
    } else {
        record.day
    };

    let booked = booked_lines(workspace_id, record).await?;
    for line in &booked {
        if parts.iter().all(|part| part.name != line.part) {
            parts.push(Part {
                name: line.part.clone(),
                lines: Vec::new(),
            });
        }
    }

    let mut posted = Vec::new();
    for Part { name, lines } in parts {
        let goes_back_to_nothing = lines.iter().all(|line| line.amount.is_zero());
        let mut difference = Vec::new();
        for line in lines {
            add(&mut difference, line);
        }
        let mut standing: Vec<Uuid> = Vec::new();
        for line in booked.iter().filter(|line| line.part == name) {
            if line.stands && !standing.contains(&line.journal_id) {
                standing.push(line.journal_id);
            }
            add(
                &mut difference,
                DoorLine {
                    account_id: line.account_id,
                    party_id: line.party_id,
                    tax_code_id: line.tax_code_id,
                    location_id: line.location_id,
                    amount: -&line.amount,
                },
            );
        }
        difference.retain(|line| !line.amount.is_zero());
        if difference.is_empty() {
            continue;
        }

        let reverses = match standing[..] {
            [only] if goes_back_to_nothing => Some(only),
            _ => None,
        };
        let entry = JournalService::create_door_entry(
            workspace_id,
            &books.functional_currency,
            actor_user_id,
            DoorEntryInput {
                entry_date,
                tax_day: (entry_date != record.day).then_some(record.day),
                description: record.words.to_string(),
                reverses,
                lines: difference,
            },
        )
        .await?;
        let journal_id = entry.header.id;
        if let Some(taken_back) = reverses {
            JournalService::link_take_back(workspace_id, taken_back, journal_id).await?;
        }

        let (id, record_type, record_id) = (str::uuid(), record.kind, record.id);
        db::query!(
            "INSERT INTO entry_sources (id, workspace_id, journal_id, receipt_id, record_type, record_id, version, part)
             VALUES ({id}, {workspace_id}, {journal_id}, {receipt_id}, {record_type}, {record_id}, {version}, {name})"
        )
        .insert()
        .await?;
        posted.push(journal_id);
    }
    Ok(posted)
}

/// The posted lines of the record, in the order in which they were booked.
async fn booked_lines(workspace_id: Uuid, record: &Record<'_>) -> laravel::Result<Vec<BookedLine>> {
    let (record_type, record_id) = (record.kind, record.id);
    db::query!(
        "SELECT source.part,
                source.journal_id,
                (jh.reverses_journal_id IS NULL AND jh.reversed_by_journal_id IS NULL) AS stands,
                jl.account_id,
                jl.party_id,
                jl.tax_code_id,
                jl.location_dimension_id AS location_id,
                jl.debit - jl.credit AS amount
         FROM entry_sources source
         INNER JOIN journal_headers jh ON jh.workspace_id = source.workspace_id AND jh.id = source.journal_id
         INNER JOIN journal_lines jl ON jl.workspace_id = jh.workspace_id AND jl.journal_header_id = jh.id
         WHERE source.workspace_id = {workspace_id}
           AND source.record_type = {record_type}
           AND source.record_id = {record_id}
           AND jh.status = 'posted'
         ORDER BY source.version, source.part, jl.line_number"
    )
    .select_as()
    .await
}

/// Adds the line to the one with the same account, person, tax code and place, or puts it at the end.
fn add(lines: &mut Vec<DoorLine>, line: DoorLine) {
    let key = |line: &DoorLine| (line.account_id, line.party_id, line.tax_code_id, line.location_id);
    let amount = line.amount.round(MONEY_SCALE);
    match lines.iter_mut().find(|other| key(other) == key(&line)) {
        Some(same) => same.amount += amount,
        None => lines.push(DoorLine { amount, ..line }),
    }
}
