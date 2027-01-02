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
    /// The date of a new entry, when that is not `day` and its part has none. Then `day` is its tax day.
    pub entry_day: Option<Date>,
    /// The description of its entries.
    pub words: String,
    /// Accounts that a new entry may have although they are not active any more, besides the ones that the record had.
    pub keeps: &'a [Uuid],
}

/// One part of a record, such as its sales, and what the books show for it. The lines are balanced.
pub(crate) struct Part {
    pub name: String,
    pub lines: Vec<DoorLine>,
    /// The date of a new entry for a part that nothing stands for.
    pub entry_day: Option<Date>,
}

/// A line of an entry that stands for a part: nothing took the entry back yet.
#[derive(db::FromRow)]
struct StandingLine {
    part: String,
    journal_id: Uuid,
    entry_number: String,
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
/// full. A part that is not in `parts` is only taken back. Bank matching treats a changed part as an amendment, and
/// one that is only taken back as a reversal. What refuses an amendment or a reversal also refuses the save.
///
/// The caller holds the record, so that no other save of it runs, and writes the receipt `receipt_id` in the same
/// transaction.
pub(crate) async fn show(
    workspace_id: Uuid,
    actor_user_id: i64,
    receipt_id: Uuid,
    record: &Record<'_>,
    version: i32,
    parts: Vec<Part>,
) -> laravel::Result<Vec<Uuid>> {
    assert_operational_write_allowed(workspace_id).await?;
    let books: Books = db::query!(
        "SELECT functional_currency, timezone, books_closed_through FROM workspaces WHERE id = {workspace_id} FOR SHARE"
    )
    .select_one_as()
    .await?
    .ok_or_else(|| laravel::Error::msg("Workspace not found"))?;

    let standing = standing_lines(workspace_id, record).await?;
    let kept_accounts = accounts_of(workspace_id, record).await?;
    let mut posted = Vec::new();
    for Change {
        name,
        wanted,
        entry_day,
        mut standing,
    } in changed_parts(record, &standing, parts)
    {
        standing.dedup_by_key(|line| line.journal_id);
        let replaces = standing.first().map(|line| line.journal_id);
        let mut taken_back_by = Vec::new();
        for &entry in &standing {
            let (entry_date, tax_day) = books.days(entry.entry_date, entry.counts_on())?;
            let taken_back = JournalService::take_back_door_entry(
                workspace_id,
                actor_user_id,
                entry.journal_id,
                entry_date,
                tax_day,
            )
            .await?;
            posted.push((taken_back.header.id, name.clone(), true));
            taken_back_by.push(taken_back.header.id);
        }
        let mut replacement = None;
        if !wanted.is_empty() {
            let (entry_date, tax_day) = books.days(date_of_new_entry(record, &standing, entry_day), record.day)?;
            assert_accounts_are_open(workspace_id, &kept_accounts, &wanted).await?;
            let input = DoorEntryInput {
                entry_date,
                tax_day,
                description: record.words.clone(),
                replaces,
                kept_accounts: kept_accounts.clone(),
                lines: wanted,
            };
            let entry =
                JournalService::create_door_entry(workspace_id, &books.functional_currency, actor_user_id, input)
                    .await?;
            posted.push((entry.header.id, name, false));
            replacement = Some(entry.header.id);
        }
        for (original, reversal_id) in standing.into_iter().zip(taken_back_by) {
            JournalService::announce_amendment(
                workspace_id,
                actor_user_id,
                original.journal_id,
                &original.entry_number,
                reversal_id,
                replacement,
                None,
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

/// A part that the books do not show yet as it is wanted.
struct Change<'a> {
    name: String,
    wanted: Vec<DoorLine>,
    entry_day: Option<Date>,
    standing: Vec<&'a StandingLine>,
}

/// The parts that differ from what stands. A part that stands and is not in `parts` is wanted without lines.
fn changed_parts<'a>(record: &Record<'_>, standing: &'a [StandingLine], mut parts: Vec<Part>) -> Vec<Change<'a>> {
    for line in standing {
        if parts.iter().all(|part| part.name != line.part) {
            parts.push(Part {
                name: line.part.clone(),
                lines: Vec::new(),
                entry_day: None,
            });
        }
    }
    let changes = parts.into_iter().map(|Part { name, lines, entry_day }| Change {
        wanted: net(lines),
        entry_day,
        standing: standing.iter().filter(|line| line.part == name).collect(),
        name,
    });
    changes
        .filter(|change| !is_shown(&change.wanted, &change.standing, record.day))
        .collect()
}

/// On an unchanged day the new entry shares the date of its take-back, so that only the difference moves.
fn date_of_new_entry(record: &Record<'_>, standing: &[&StandingLine], entry_day: Option<Date>) -> Date {
    let same_day = standing.iter().find(|line| line.counts_on() == record.day);
    same_day.map_or(entry_day.or(record.entry_day).unwrap_or(record.day), |line| {
        line.entry_date
    })
}

/// Whether these lines of a part stand already and count on this day.
fn is_shown(wanted: &[DoorLine], standing: &[&StandingLine], day: Date) -> bool {
    let shown = net(standing.iter().map(|line| line.line()));
    wanted.len() == shown.len()
        && wanted.iter().all(|line| shown.contains(line))
        && standing.iter().all(|line| line.counts_on() == day)
}

/// Whether `show` with these lines as the only part of the record posts nothing. It only reads.
pub(crate) async fn shows_already(
    workspace_id: Uuid,
    record: &Record<'_>,
    lines: Vec<DoorLine>,
) -> laravel::Result<bool> {
    let standing = read_standing_lines(workspace_id, record).await?;
    Ok(is_shown(&net(lines), &standing.iter().collect::<Vec<_>>(), record.day))
}

/// The lines of the only part of the record that do not stand already, one for each account, person, tax code and place.
pub(crate) async fn changed_lines(
    workspace_id: Uuid,
    record: &Record<'_>,
    lines: Vec<DoorLine>,
) -> laravel::Result<Vec<DoorLine>> {
    let standing = read_standing_lines(workspace_id, record).await?;
    let shown = net(standing
        .iter()
        .filter(|line| line.counts_on() == record.day)
        .map(StandingLine::line));
    let mut changed = net(lines);
    changed.retain(|line| !shown.contains(line));
    Ok(changed)
}

/// Locks what stands for all these records, in the order of the entries, before the first of them is taken back.
pub(crate) async fn hold_entries(workspace_id: Uuid, records: &[Record<'_>]) -> laravel::Result<()> {
    let mut journal_ids = Vec::new();
    for record in records {
        let standing = read_standing_lines(workspace_id, record).await?;
        journal_ids.extend(standing.iter().map(|line| line.journal_id));
    }
    JournalService::lock_journals(workspace_id, &journal_ids).await
}

/// The entry date and the tax day that `show` gives a new entry on `day`. It only reads.
pub(crate) async fn written_on(workspace_id: Uuid, day: Date) -> laravel::Result<(Date, Option<Date>)> {
    let books: Books = db::query!(
        "SELECT functional_currency, timezone, books_closed_through FROM workspaces WHERE id = {workspace_id}"
    )
    .select_one_as()
    .await?
    .ok_or_else(|| laravel::Error::msg("Workspace not found"))?;
    books.days(day, day)
}

/// A line of an entry that `show` would post.
pub(crate) struct PlannedLine {
    pub part: String,
    /// Whether its entry takes an older one back.
    pub takes_back: bool,
    /// The date that the entry has while the books are open there.
    pub own_date: Date,
    pub entry_date: Date,
    pub tax_day: Option<Date>,
    pub account_id: Uuid,
    pub amount: Decimal,
}

/// What `show` with these parts posts for the record. It only reads, and refuses what `show` refuses.
pub(crate) async fn planned_lines(
    workspace_id: Uuid,
    record: &Record<'_>,
    parts: Vec<Part>,
) -> laravel::Result<Vec<PlannedLine>> {
    let books: Books = db::query!(
        "SELECT functional_currency, timezone, books_closed_through FROM workspaces WHERE id = {workspace_id}"
    )
    .select_one_as()
    .await?
    .ok_or_else(|| laravel::Error::msg("Workspace not found"))?;
    let standing = read_standing_lines(workspace_id, record).await?;
    let kept_accounts = accounts_of(workspace_id, record).await?;
    let mut lines = Vec::new();
    for change in changed_parts(record, &standing, parts) {
        for line in &change.standing {
            let (entry_date, tax_day) = books.days(line.entry_date, line.counts_on())?;
            JournalService::assert_not_in_finalized_reconciliation(line.journal_id).await?;
            lines.push(PlannedLine {
                part: change.name.clone(),
                takes_back: true,
                own_date: line.entry_date,
                entry_date,
                tax_day,
                account_id: line.account_id,
                amount: -&line.amount,
            });
        }
        if change.wanted.is_empty() {
            continue;
        }
        let own_date = date_of_new_entry(record, &change.standing, change.entry_day);
        let (entry_date, tax_day) = books.days(own_date, record.day)?;
        assert_accounts_are_open(workspace_id, &kept_accounts, &change.wanted).await?;
        if let Some(replaced) = change.standing.first() {
            let replaced = JournalService::get_journal(workspace_id, replaced.journal_id).await?;
            ReconciliationService::assert_matches_can_move(
                workspace_id,
                &replaced.lines,
                entry_date,
                &books.functional_currency,
                &change.wanted,
            )
            .await?;
        }
        lines.extend(change.wanted.into_iter().map(|line| PlannedLine {
            part: change.name.clone(),
            takes_back: false,
            own_date,
            entry_date,
            tax_day,
            account_id: line.account_id,
            amount: line.amount,
        }));
    }
    Ok(lines)
}

/// The accounts that an entry of the record ever had, and the ones that it keeps.
///
/// Decided: an entry that is posted again keeps its accounts, also when one is not active any more, because the money was
/// there on that day. The price is that an account can still change after it was set inactive.
async fn accounts_of(workspace_id: Uuid, record: &Record<'_>) -> laravel::Result<Vec<Uuid>> {
    let (record_type, record_id) = (record.kind, record.id);
    let mut accounts: Vec<Uuid> = db::query!(
        "SELECT DISTINCT jl.account_id
         FROM entry_sources source
         INNER JOIN journal_lines jl
             ON jl.workspace_id = source.workspace_id AND jl.journal_header_id = source.journal_id
         WHERE source.workspace_id = {workspace_id} AND source.record_type = {record_type}
           AND source.record_id = {record_id}"
    )
    .select_as()
    .await?;
    accounts.extend(record.keeps);
    Ok(accounts)
}

/// Refuses an account that is not active, except one of `kept`, and names it.
async fn assert_accounts_are_open(workspace_id: Uuid, kept: &[Uuid], lines: &[DoorLine]) -> laravel::Result<()> {
    for line in lines.iter().filter(|line| !kept.contains(&line.account_id)) {
        let account_id = line.account_id;
        let closed: Option<(String, String)> = db::query!(
            "SELECT account_number, name FROM accounts
             WHERE workspace_id = {workspace_id} AND id = {account_id} AND NOT is_active"
        )
        .select_one_as()
        .await?;
        if let Some((number, name)) = closed {
            return Err(laravel::Error::msg(format!(
                "The account '{number} {name}' is not active. Activate it first."
            )));
        }
    }
    Ok(())
}

/// What the books showed for the record before this receipt changed it. A part that the receipt did not change is as it
/// stands. A part that it took back has the date of that take-back, so that an Undo writes where the receipt wrote.
pub(crate) async fn parts_before(
    workspace_id: Uuid,
    record: &Record<'_>,
    receipt_id: Uuid,
) -> laravel::Result<Vec<Part>> {
    #[derive(db::FromRow)]
    struct OldLine {
        part: String,
        account_id: Uuid,
        party_id: Option<Uuid>,
        tax_code_id: Option<Uuid>,
        location_id: Option<Uuid>,
        amount: Decimal,
        taken_back_on: Date,
    }
    let (record_type, record_id) = (record.kind, record.id);
    let changed: Vec<String> = db::query!(
        "SELECT DISTINCT part FROM entry_sources
         WHERE workspace_id = {workspace_id} AND receipt_id = {receipt_id} AND record_type = {record_type}
           AND record_id = {record_id}"
    )
    .select_as()
    .await?;
    let old_lines: Vec<OldLine> = db::query!(
        "SELECT source.part, jl.account_id, jl.party_id, jl.tax_code_id, jl.location_dimension_id AS location_id,
                jl.debit - jl.credit AS amount, jh.entry_date AS taken_back_on
         FROM entry_sources source
         INNER JOIN journal_headers jh ON jh.workspace_id = source.workspace_id AND jh.id = source.journal_id
         INNER JOIN journal_lines jl
             ON jl.workspace_id = jh.workspace_id AND jl.journal_header_id = jh.reverses_journal_id
         WHERE source.workspace_id = {workspace_id} AND source.receipt_id = {receipt_id}
           AND source.record_type = {record_type} AND source.record_id = {record_id} AND source.takes_back
         ORDER BY source.part, jl.journal_header_id, jl.line_number"
    )
    .select_as()
    .await?;
    let taken_back: Vec<(String, Date)> = old_lines
        .iter()
        .map(|line| (line.part.clone(), line.taken_back_on))
        .collect();
    let standing = read_standing_lines(workspace_id, record).await?;
    let unchanged = standing.iter().filter(|line| !changed.contains(&line.part));
    let lines = unchanged.map(|line| (line.part.clone(), line.line()));
    let lines = lines.chain(old_lines.into_iter().map(|line| {
        let OldLine {
            part,
            account_id,
            party_id,
            tax_code_id,
            location_id,
            amount,
            taken_back_on: _,
        } = line;
        let line = DoorLine {
            account_id,
            party_id,
            tax_code_id,
            location_id,
            amount,
        };
        (part, line)
    }));
    let mut parts = in_parts(lines);
    for part in &mut parts {
        let date = taken_back.iter().find(|(name, _)| *name == part.name);
        part.entry_day = date.map(|(_, date)| *date);
    }
    Ok(parts)
}

/// Puts the lines with the same part together, in the order in which the parts come.
pub(crate) fn in_parts(lines: impl IntoIterator<Item = (String, DoorLine)>) -> Vec<Part> {
    let mut parts: Vec<Part> = Vec::new();
    for (name, line) in lines {
        match parts.iter_mut().find(|part| part.name == name) {
            Some(part) => part.lines.push(line),
            None => parts.push(Part {
                name,
                lines: vec![line],
                entry_day: None,
            }),
        }
    }
    parts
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
    read_standing_lines(workspace_id, record).await
}

async fn read_standing_lines(workspace_id: Uuid, record: &Record<'_>) -> laravel::Result<Vec<StandingLine>> {
    let (record_type, record_id) = (record.kind, record.id);
    db::query!(
        "SELECT source.part,
                source.journal_id,
                jh.entry_number,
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
