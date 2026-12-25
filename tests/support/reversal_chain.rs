use app::accounting::{CreateJournalInput, JournalLineInput, JournalService, TransactionKind};
use laravel::db;
use laravel::numeric::Decimal;
use laravel::str::Uuid;
use laravel::time::civil::Date;

#[derive(db::FromRow)]
struct Line {
    account_id: Uuid,
    debit: Decimal,
    credit: Decimal,
    tax_code_id: Option<Uuid>,
}

/// Books the reversal of any posted entry, also of a reversal, in the form that stored books have.
pub async fn store_reversal(ws_id: Uuid, user_id: i64, journal_id: Uuid, date: &str) -> laravel::Result<Uuid> {
    let lines: Vec<Line> = db::query!(
        "SELECT account_id, debit, credit, tax_code_id FROM journal_lines
         WHERE workspace_id = {ws_id} AND journal_header_id = {journal_id}"
    )
    .select_as()
    .await?;
    let entry_date: Date = date.parse().expect("valid ISO date");
    let input = CreateJournalInput {
        entry_date,
        transaction_type: TransactionKind::Journal,
        description: "Reversal".into(),
        reference: None,
        currency_code: "PHP".into(),
        exchange_rate: None,
        party_id: None,
        idempotency_key: None,
        lines: lines
            .into_iter()
            .map(|line| JournalLineInput {
                account_id: line.account_id,
                description: None,
                debit: line.credit,
                credit: line.debit,
                party_id: None,
                tax_code_id: line.tax_code_id,
                dimension_id: None,
            })
            .collect(),
    };
    let draft = JournalService::create_journal(ws_id, "PHP", user_id, input, false).await?;
    let reversal_id = draft.header.id;
    db::query!("UPDATE journal_headers SET reverses_journal_id = {journal_id} WHERE id = {reversal_id}")
        .update()
        .await?;
    JournalService::post_draft(ws_id, user_id, reversal_id).await?;
    db::query!("UPDATE journal_headers SET reversed_by_journal_id = {reversal_id} WHERE id = {journal_id}")
        .update()
        .await?;
    Ok(reversal_id)
}
