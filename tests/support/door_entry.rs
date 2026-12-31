use laravel::db;
use laravel::str::{self, Uuid};
use laravel::time::civil::Date;

/// One line of an entry: account number, tax code, debit, credit.
pub type Line<'a> = (&'a str, Option<&'a str>, &'a str, &'a str);

/// Posts an entry the way a card leaves it, in plain SQL: first a draft with its lines, then posted.
/// With `reverses`, it takes back that entry, and both name each other.
pub async fn post_door_entry(
    ws_id: Uuid,
    user_id: i64,
    day: Date,
    tax_day: Option<Date>,
    reverses: Option<Uuid>,
    lines: &[Line<'_>],
) -> laravel::Result<Uuid> {
    let id = str::uuid();
    db::query!(
        "INSERT INTO journal_headers (
             id, workspace_id, entry_date, tax_day, transaction_type, status, description, currency_code,
             reverses_journal_id, created_by, source
         )
         VALUES (
             {id}, {ws_id}, {day}, {tax_day}, 'journal', 'draft', 'Saved with a card', 'PHP',
             {reverses}, {user_id}, 'system'
         )"
    )
    .insert()
    .await?;
    for (position, &(number, code, debit, credit)) in (1_i32..).zip(lines) {
        let line_id = str::uuid();
        db::query!(
            "INSERT INTO journal_lines (
                 id, workspace_id, journal_header_id, line_number, account_id, tax_code_id,
                 debit, credit, currency_code, exchange_rate, foreign_debit, foreign_credit
             )
             VALUES (
                 {line_id}, {ws_id}, {id}, {position},
                 (SELECT id FROM accounts WHERE workspace_id = {ws_id} AND account_number = {number}),
                 (SELECT id FROM tax_codes WHERE workspace_id = {ws_id} AND code = {code}),
                 {debit}::text::numeric, {credit}::text::numeric, 'PHP', 1,
                 {debit}::text::numeric, {credit}::text::numeric
             )"
        )
        .insert()
        .await?;
    }
    db::query!(
        "UPDATE journal_headers
         SET status = 'posted', entry_number = {id}::uuid::text, posted_at = now(), posted_by = {user_id}
         WHERE id = {id}"
    )
    .update()
    .await?;
    if let Some(original) = reverses {
        db::query!("UPDATE journal_headers SET reversed_by_journal_id = {id} WHERE id = {original}")
            .update()
            .await?;
    }
    Ok(id)
}
