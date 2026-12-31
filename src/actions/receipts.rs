//! The proof of each save.

use laravel::db;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};

use super::Listed;
use super::kinds::Blanks;

/// What a receipt shows about a save.
#[derive(Debug, Serialize, db::FromRow)]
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
    } = receipt;
    let (action, version, effect) = (listed.name, listed.version, listed.effect.as_str());
    let blanks = serde_json::to_value(blanks)?;
    db::query!(
        "INSERT INTO action_receipts (
             id, workspace_id, action, action_version, effect, repeat_key, request_hash, blanks, before, records,
             actor_id
         )
         VALUES (
             {id}, {workspace_id}, {action}, {version}, {effect}, {repeat_key}, {request_hash}, {blanks}, {before},
             {records}, {actor_user_id}
         )
         RETURNING id, action, action_version, blanks, records, created_at, request_hash, false AS is_taken_back"
    )
    .insert_returning_as()
    .await?
    .ok_or_else(|| laravel::Error::msg("Failed to write the receipt"))
}
