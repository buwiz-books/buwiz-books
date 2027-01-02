//! The proof of each save, and the check that every proof fits the books.

use laravel::db;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use laravel::time::civil::Date;
use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};

use super::Listed;
use super::answers::ask_about_receipts;
use super::kinds::Blanks;
use crate::tenancy::with_admin_context;

/// What a receipt shows about a save.
#[derive(Debug, Clone, Serialize, db::FromRow)]
pub(crate) struct Receipt {
    pub id: Uuid,
    pub action: String,
    pub action_version: i32,
    pub blanks: Value,
    pub records: Value,
    pub created_at: Timestamp,
    #[serde(skip)]
    pub request_hash: String,
    #[serde(skip)]
    pub is_taken_back: bool,
}

pub(crate) struct NewReceipt<'a> {
    pub id: Uuid,
    pub repeat_key: &'a str,
    pub request_hash: &'a str,
    pub blanks: &'a Blanks,
    /// The record as it was before a change.
    pub before: Option<Value>,
    /// Each record that was saved, with the number of entries that it posted.
    pub records: Value,
    /// The receipt that this one takes back.
    pub undoes: Option<Uuid>,
}

/// The hash of what a call asks for. It is made from the checked values, so "1,500" and "1500" ask for the same.
pub(crate) fn request_hash(listed: &Listed, blanks: &Blanks) -> laravel::Result<String> {
    hash(&(listed.name, listed.version, blanks))
}

pub(crate) fn hash(value: &impl Serialize) -> laravel::Result<String> {
    Ok(hex::encode(Sha256::digest(serde_json::to_vec(value)?)))
}

/// The receipt of an earlier save with this key. The caller holds the token of the key.
pub(crate) async fn find(workspace_id: Uuid, action: &str, repeat_key: &str) -> laravel::Result<Option<Receipt>> {
    db::query!(
        "SELECT r.id, r.action, r.action_version, r.blanks, r.records, r.created_at, r.request_hash,
                EXISTS (
                    SELECT 1 FROM action_receipts undo
                    WHERE undo.workspace_id = r.workspace_id AND undo.undoes_receipt_id = r.id
                ) AS is_taken_back
         FROM action_receipts r
         WHERE r.workspace_id = {workspace_id} AND r.action = {action} AND r.repeat_key = {repeat_key}"
    )
    .select_one_as()
    .await
}

/// The receipt with this ID, only when it is of this business. It takes no lock, because no receipt ever changes.
pub(crate) async fn with_id(workspace_id: Uuid, id: Uuid) -> laravel::Result<Option<Receipt>> {
    db::query!(
        "SELECT r.id, r.action, r.action_version, r.blanks, r.records, r.created_at, r.request_hash,
                EXISTS (
                    SELECT 1 FROM action_receipts undo
                    WHERE undo.workspace_id = r.workspace_id AND undo.undoes_receipt_id = r.id
                ) AS is_taken_back
         FROM action_receipts r
         WHERE r.workspace_id = {workspace_id} AND r.id = {id}"
    )
    .select_one_as()
    .await
}

pub(crate) async fn write(
    workspace_id: Uuid,
    actor_user_id: i64,
    listed: &Listed,
    receipt: NewReceipt<'_>,
) -> laravel::Result<Receipt> {
    let NewReceipt {
        id,
        repeat_key,
        request_hash,
        blanks,
        before,
        records,
        undoes,
    } = receipt;
    let (action, version, effect) = (listed.name, listed.version, listed.effect.as_str());
    let blanks = serde_json::to_value(blanks)?;
    db::query!(
        "INSERT INTO action_receipts (
             id, workspace_id, action, action_version, effect, repeat_key, request_hash, blanks, before, records,
             actor_id, undoes_receipt_id
         )
         VALUES (
             {id}, {workspace_id}, {action}, {version}, {effect}, {repeat_key}, {request_hash}, {blanks}, {before},
             {records}, {actor_user_id}, {undoes}
         )
         RETURNING id, action, action_version, blanks, records, created_at, request_hash, false AS is_taken_back"
    )
    .insert_returning_as()
    .await?
    .ok_or_else(|| laravel::Error::msg("Failed to write the receipt"))
}

/// Something in the books and the receipts that does not fit.
#[derive(Debug, PartialEq, db::FromRow)]
pub struct Misfit {
    pub workspace_id: Uuid,
    /// `entry` or `receipt`.
    pub kind: String,
    pub id: Uuid,
}

/// Decided: an entry of a card has one bridge row, and a receipt has as many as its records say. A receipt that does not
/// say how many entries it made is a misfit too, and is not read as 0. The price is that every action writes the number,
/// also a 0.
///
/// Each side reads its tables in one pass and joins them, without a query for each row, so the check grows only as fast
/// as the books.
pub async fn misfits() -> laravel::Result<Vec<Misfit>> {
    with_admin_context(async || {
        db::query!(
            "WITH bridge AS (
                 SELECT workspace_id, receipt_id, COUNT(*) AS entries
                 FROM entry_sources
                 GROUP BY workspace_id, receipt_id
             )
             SELECT h.workspace_id, 'entry' AS kind, h.id
             FROM journal_headers h
             LEFT JOIN entry_sources e ON e.workspace_id = h.workspace_id AND e.journal_id = h.id
             WHERE h.source = 'system' AND e.id IS NULL
             UNION ALL
             SELECT r.workspace_id, 'receipt' AS kind, r.id
             FROM action_receipts r
             LEFT JOIN bridge ON bridge.workspace_id = r.workspace_id AND bridge.receipt_id = r.id
             WHERE (SELECT SUM((saved.record->>'entries')::bigint) FROM jsonb_array_elements(r.records) saved(record))
                   IS DISTINCT FROM COALESCE(bridge.entries, 0)
                OR EXISTS (
                   SELECT 1 FROM jsonb_array_elements(r.records) saved(record)
                   WHERE saved.record->>'entries' IS NULL
                )
             ORDER BY 1, 2, 3"
        )
        .select_as()
        .await
    })
    .await
}

/// A save that still stands, for the line that says what happened.
#[derive(db::FromRow)]
pub(crate) struct StandingSave {
    pub id: Uuid,
    pub action: String,
    pub action_version: i32,
    pub person: String,
    pub created_at: Timestamp,
    pub blanks: Value,
    /// The name of the shop that its blanks name.
    pub shop: Option<String>,
    /// What was learned, and the account of it.
    pub learned: Option<String>,
    pub account: Option<String>,
}

/// The day that a shop has now, and when it began.
#[derive(Serialize)]
pub(crate) struct DayNow {
    pub shop: Option<Uuid>,
    pub day: Date,
    pub since: Timestamp,
}

/// The newest saves of today that nobody took back. An Undo is not one of them. Today is the day of the shop that the save
/// names, and `other` for a save without one of these shops.
///
/// Decided: a save that names another day is not one of today, because beside "Still open" it would say that today is
/// closed. The price is that a day which is saved late is only on the page of its shop.
pub(crate) async fn standing_today(
    workspace_id: Uuid,
    shops: &[DayNow],
    other: &DayNow,
    most: i64,
) -> laravel::Result<Vec<StandingSave>> {
    let (shops, day, since) = (serde_json::to_value(shops)?, other.day.to_string(), other.since);
    db::query!(
        "SELECT r.id, r.action, r.action_version, u.name AS person, r.created_at, r.blanks, s.name AS shop,
                l.their_words AS learned, a.name AS account
         FROM action_receipts r
         JOIN users u ON u.id = r.actor_id
         LEFT JOIN shops s ON s.workspace_id = r.workspace_id AND s.id::text = r.blanks->>'shop'
         LEFT JOIN learned_answers l ON l.workspace_id = r.workspace_id AND l.id::text = r.records->0->>'id'
         LEFT JOIN accounts a ON a.workspace_id = l.workspace_id AND a.id = l.account_id
         LEFT JOIN jsonb_to_recordset({shops}) AS now_there(shop TEXT, day TEXT, since TIMESTAMPTZ)
             ON now_there.shop = r.blanks->>'shop'
         WHERE r.workspace_id = {workspace_id} AND r.created_at >= COALESCE(now_there.since, {since})
           AND COALESCE(r.blanks->>'day' = COALESCE(now_there.day, {day}), TRUE) AND r.undoes_receipt_id IS NULL
           AND NOT EXISTS (
               SELECT 1 FROM action_receipts undo
               WHERE undo.workspace_id = r.workspace_id AND undo.undoes_receipt_id = r.id
           )
         ORDER BY r.created_at DESC, r.id
         LIMIT {most}"
    )
    .select_as()
    .await
}

/// Writes one line in the log: whether every receipt still fits the books. Each business where one does not fit gets one
/// question, which ends with the first check that finds nothing.
pub async fn check_receipts() -> laravel::Result<()> {
    let misfits = misfits().await?;
    match misfits.first() {
        None => tracing::info!("every receipt fits the books"),
        Some(first) => tracing::warn!(
            count = misfits.len(),
            ?first,
            "receipts or entries do not fit the books"
        ),
    }
    ask_about_receipts(misfits.iter().map(|misfit| misfit.workspace_id).collect()).await
}
