//! Which lines of the entries that a card saved wait for a bank match. The entries of other sources are not looked at.

use std::collections::{HashMap, HashSet};

use laravel::db;
use laravel::numeric::Decimal;
use laravel::str::Uuid;
use laravel::time::civil::Date;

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

/// The lines of card entries on a bank account that no bank line can be matched to. For each fix or Undo of a card the
/// first of these holds:
///
/// 1. The new line has the amount and the date of the old one, so it stands in for it: the old line and its
///    take-back are left out, whatever the date of the take-back.
/// 2. The old line and its take-back have the same date: these two are left out.
/// 3. The take-back and the new line cancel on the same date: these two are left out.
///
/// A matched line is never left out. Every line that is not left out can be matched.
pub(crate) async fn left_out_lines(workspace_id: Uuid, financial_account_id: Uuid) -> laravel::Result<HashSet<Uuid>> {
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
           AND jh.source = 'system'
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
