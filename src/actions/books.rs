//! The bridge from what a card saved to the journal.

use laravel::db;
use laravel::numeric::Decimal;
use laravel::str::{self, Uuid};
use laravel::time::civil::Date;

use crate::accounting::journal::{DoorEntryInput, DoorLine};
use crate::accounting::{JournalService, MONEY_SCALE, ReconciliationService, date_in_timezone};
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

/// A line of an entry that stands for a part: nothing took the entry back yet.
#[derive(db::FromRow)]
struct StandingLine {
    part: String,
    journal_id: Uuid,
    entry_date: Date,
    tax_day: Option<Date>,
    account_id: Uuid,
    party_id: Option<Uuid>,
    tax_code_id: Option<Uuid>,
    location_id: Option<Uuid>,
    amount: Decimal,
}

impl StandingLine {
    /// The day that counts for tax.
    fn counts_on(&self) -> Date {
        self.tax_day.unwrap_or(self.entry_date)
    }

    fn line(&self) -> DoorLine {
        DoorLine {
            account_id: self.account_id,
            party_id: self.party_id,
            tax_code_id: self.tax_code_id,
            location_id: self.location_id,
            amount: self.amount.clone(),
        }
    }
}

#[derive(db::FromRow)]
struct Books {
    functional_currency: String,
    timezone: String,
    books_closed_through: Option<Date>,
}

impl Books {
    /// The entry date and the tax day of an entry that belongs on `date` and counts for tax on `counts_on`. When the
    /// month of `date` is closed, the entry is written today.
    fn days(&self, date: Date, counts_on: Date) -> laravel::Result<(Date, Option<Date>)> {
        let is_closed = |date: Date| self.books_closed_through.is_some_and(|closed| date <= closed);
        let entry_date = if is_closed(date) {
            let today = date_in_timezone(laravel::now().timestamp(), &self.timezone);
            if is_closed(today) {
                return Err(laravel::Error::msg(
                    "The books are closed until today. Open them first, or do this tomorrow.",
                ));
            }
            today
        } else {
            date
        };
        Ok((entry_date, (entry_date != counts_on).then_some(counts_on)))
    }
}

/// Makes the books show exactly `parts` for this version of the record, and returns the entries that it posted. A part
/// that is the same on the same day posts nothing. A part that changed is taken back in full, and then posted again in
/// full. A part that is not in `parts` is only taken back. When the take-back has the date of the old entry, its bank
/// match goes along to a new line with the same amount on the same account, or is removed when there is none. When the
/// take-back has a later date, the match stays where it is, and so it does in a finished bank check.
///
/// The caller holds the record, so that no other save of it runs, and writes the receipt `receipt_id` in the same
/// transaction.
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

    let standing = standing_lines(workspace_id, record).await?;
    for line in &standing {
        if parts.iter().all(|part| part.name != line.part) {
            parts.push(Part {
                name: line.part.clone(),
                lines: Vec::new(),
            });
        }
    }

    let mut posted = Vec::new();
    for Part { name, lines } in parts {
        let mut standing: Vec<&StandingLine> = standing.iter().filter(|line| line.part == name).collect();
        let wanted = net(lines);
        let shown = net(standing.iter().map(|line| line.line()));
        let same_lines = wanted.len() == shown.len() && wanted.iter().all(|line| shown.contains(line));
        if same_lines && standing.iter().all(|line| line.counts_on() == record.day) {
            continue;
        }

        standing.dedup_by_key(|line| line.journal_id);
        let mut taken_back_on_their_day = Vec::new();
        let replaces = match standing.first() {
            Some(line) => Some(line.journal_id),
            None => last_taken_back(workspace_id, record, &name).await?,
        };
        for entry in standing {
            let (entry_date, tax_day) = books.days(entry.entry_date, entry.counts_on())?;
            let old = JournalService::get_journal(workspace_id, entry.journal_id).await?;
            if entry_date == entry.entry_date {
                taken_back_on_their_day.push(old);
            }
            let taken_back = JournalService::take_back_door_entry(
                workspace_id,
                actor_user_id,
                entry.journal_id,
                entry_date,
                tax_day,
            )
            .await?;
            posted.push((taken_back.header.id, name.clone(), true));
        }
        let mut new_entry = None;
        if !wanted.is_empty() {
            let (entry_date, tax_day) = books.days(record.day, record.day)?;
            let input = DoorEntryInput {
                entry_date,
                tax_day,
                description: record.words.to_string(),
                replaces,
                lines: wanted,
            };
            let entry =
                JournalService::create_door_entry(workspace_id, &books.functional_currency, actor_user_id, input)
                    .await?;
            posted.push((entry.header.id, name, false));
            new_entry = Some(entry);
        }
        for old in taken_back_on_their_day {
            ReconciliationService::move_matches_to_replacement(
                workspace_id,
                actor_user_id,
                &old.lines,
                new_entry.as_ref(),
                true,
            )
            .await?;
        }
    }

    let (record_type, record_id) = (record.kind, record.id);
    for (journal_id, part, takes_back) in &posted {
        let id = str::uuid();
        db::query!(
            "INSERT INTO entry_sources (
                 id, workspace_id, journal_id, receipt_id, record_type, record_id, version, part, takes_back
             )
             VALUES (
                 {id}, {workspace_id}, {journal_id}, {receipt_id}, {record_type}, {record_id}, {version}, {part},
                 {takes_back}
             )"
        )
        .insert()
        .await?;
    }
    Ok(posted.into_iter().map(|(journal_id, ..)| journal_id).collect())
}

/// The lines of the entries that stand for the record, entry by entry. It locks the entries, so that their bank matches
/// stay as they are until the end of the save.
async fn standing_lines(workspace_id: Uuid, record: &Record<'_>) -> laravel::Result<Vec<StandingLine>> {
    let (record_type, record_id) = (record.kind, record.id);
    db::query!(
        "SELECT jh.id
         FROM journal_headers jh
         WHERE jh.workspace_id = {workspace_id}
           AND jh.reversed_by_journal_id IS NULL
           AND jh.id IN (
               SELECT journal_id FROM entry_sources
               WHERE workspace_id = {workspace_id} AND record_type = {record_type} AND record_id = {record_id}
                 AND NOT takes_back
           )
         ORDER BY jh.id
         FOR UPDATE"
    )
    .statement()
    .await?;
    db::query!(
        "SELECT source.part,
                source.journal_id,
                jh.entry_date,
                jh.tax_day,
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
           AND NOT source.takes_back
           AND jh.status = 'posted'
           AND jh.reversed_by_journal_id IS NULL
         ORDER BY source.version, source.part, jl.line_number"
    )
    .select_as()
    .await
}

/// The last entry of a part for which nothing stands, because an Undo took it back.
async fn last_taken_back(workspace_id: Uuid, record: &Record<'_>, part: &str) -> laravel::Result<Option<Uuid>> {
    let (record_type, record_id) = (record.kind, record.id);
    db::query!(
        "SELECT journal_id
         FROM entry_sources
         WHERE workspace_id = {workspace_id} AND record_type = {record_type} AND record_id = {record_id}
           AND part = {part} AND NOT takes_back
         ORDER BY version DESC
         LIMIT 1"
    )
    .scalar()
    .await
}

/// One line for each account, person, tax code and place, without the ones that come to zero.
fn net(lines: impl IntoIterator<Item = DoorLine>) -> Vec<DoorLine> {
    let key = |line: &DoorLine| (line.account_id, line.party_id, line.tax_code_id, line.location_id);
    let mut net: Vec<DoorLine> = Vec::new();
    for line in lines {
        let amount = line.amount.round(MONEY_SCALE);
        match net.iter_mut().find(|other| key(other) == key(&line)) {
            Some(same) => same.amount += amount,
            None => net.push(DoorLine { amount, ..line }),
        }
    }
    net.retain(|line| !line.amount.is_zero());
    net
}
