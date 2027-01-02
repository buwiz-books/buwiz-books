//! What the people of a business taught the app, and the questions that wait for them.

use std::collections::{BTreeMap, BTreeSet};

use laravel::db;
use laravel::str::{self, Uuid};
use laravel::time::Timestamp;
use serde::Serialize;
use serde_json::{Value, json};

use super::cost_words::{self, CostAccount};
use super::kinds::name_key;
use super::{Action, Who};
use crate::models::WorkspaceRole;
use crate::tenancy::with_admin_context;

/// What a row of `questions` of this app version asks.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Asks {
    /// Which account a cost with these words belongs to.
    CostWord,
    /// Somebody has to look at receipts that do not fit the books. No answer helps.
    Receipts,
}

impl Asks {
    const ALL: [Self; 2] = [Self::CostWord, Self::Receipts];

    fn as_str(self) -> &'static str {
        match self {
            Self::CostWord => "cost_word",
            Self::Receipts => "receipts",
        }
    }

    pub fn find(kind: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|asks| asks.as_str() == kind)
    }
}

/// The people who get the questions of this file, as `for_right` has it.
const FOR: (Who, &str) = (Who::MayBook, "may_book");

/// The longest words that can be learned, in letters.
const LONGEST: usize = 80;
const RECEIPTS_KEY: &str = "receipts.fit";

/// The words of a cost that nobody taught the app yet.
#[derive(Debug, Clone)]
pub(super) struct UnknownWord(pub String);

/// The account of a cost: first what a person taught the app, then what `cost_words` knows, then Operating Expenses. Only
/// the last one comes with words to ask about.
///
/// Decided: words of more than 80 letters are not asked about, because nobody types them the same way again. The price is
/// that such a cost stays in Operating Expenses until somebody moves it.
pub(super) async fn cost_account(
    workspace_id: Uuid,
    what: &str,
) -> laravel::Result<(CostAccount, Option<UnknownWord>)> {
    if let Some(account) = learned_account(workspace_id, what).await? {
        return Ok((account, None));
    }
    if let Some(account) = cost_words::account_for(workspace_id, what).await? {
        return Ok((account, None));
    }
    let can_be_learned = [what, &name_key(what)]
        .iter()
        .all(|words| (1..=LONGEST).contains(&words.chars().count()));
    Ok((
        cost_words::other_costs(workspace_id).await?,
        can_be_learned.then(|| UnknownWord(what.to_owned())),
    ))
}

/// Decided: an answer that holds always is used for every cost that is saved after it, also on an earlier day, because it
/// says what the words mean. The price is that `starts_on` only tells when it was given.
///
/// Decided: an answer whose account takes no costs any more is not used, so the words are unknown again. The price is one
/// question again.
async fn learned_account(workspace_id: Uuid, what: &str) -> laravel::Result<Option<CostAccount>> {
    let words_key = name_key(what);
    db::query!(
        "SELECT a.id, a.account_number, a.name
         FROM learned_answers l
         JOIN accounts a ON a.workspace_id = l.workspace_id AND a.id = l.account_id
         WHERE l.workspace_id = {workspace_id} AND l.topic = 'account' AND l.words_key = {words_key}
           AND l.shop_id IS NULL AND l.always AND l.taken_back_at IS NULL
           AND a.is_active AND a.account_type IN ('expense', 'cost_of_revenue')"
    )
    .select_one_as()
    .await
}

/// Leaves one question for each of these words. A save calls it after everything else that it writes.
///
/// Decided: the question is about the words and not about a cost, so it stays when that cost is taken back. The price is a
/// question about a word that no cost has any more.
pub(super) async fn ask_about(
    workspace_id: Uuid,
    words: impl IntoIterator<Item = &UnknownWord>,
) -> laravel::Result<()> {
    // In the order of their keys, so that two saves with the same words never wait for each other in a circle.
    let by_key: BTreeMap<String, &str> = words
        .into_iter()
        .map(|UnknownWord(what)| (name_key(what), what.as_str()))
        .collect();
    for (key, what) in by_key {
        let same_key = format!("cost.word:{key}");
        db::query!("SELECT id FROM questions WHERE workspace_id = {workspace_id} AND same_key = {same_key} FOR UPDATE")
            .statement()
            .await?;
        // Somebody may have answered since this save looked the words up.
        if learned_account(workspace_id, what).await?.is_some() {
            continue;
        }
        let action = Action::CostSave.listed().name;
        let words = "Where does “:what” belong?";
        open(
            workspace_id,
            Asks::CostWord,
            action,
            json!({ "what": what }),
            words,
            &same_key,
        )
        .await?;
    }
    Ok(())
}

/// Decided: one key has one row for good. A question that is asked again opens its row, and one that is open already stays
/// as it is. The price is that the row keeps only the newest answer: the older ones are in `learned_answers`.
async fn open(
    workspace_id: Uuid,
    asks: Asks,
    action: &str,
    blanks: Value,
    words: &str,
    same_key: &str,
) -> laravel::Result<()> {
    let (id, kind, (_, for_right)) = (str::uuid(), asks.as_str(), FOR);
    let missing = match asks {
        Asks::CostWord => "{account}",
        Asks::Receipts => "{}",
    };
    db::query!(
        "INSERT INTO questions (id, workspace_id, kind, action, blanks, missing, words, same_key, for_right)
         VALUES (
             {id}, {workspace_id}, {kind}, {action}, {blanks}, {missing}::text::text[], {words}, {same_key}, {for_right}
         )
         ON CONFLICT (workspace_id, same_key) DO UPDATE
         SET state = 'open', later_until = NULL, answer = NULL, answered_by = NULL, receipt_id = NULL,
             updated_at = now()
         WHERE questions.state IN ('done', 'gone')"
    )
    .insert()
    .await?;
    Ok(())
}

/// Asks each of these businesses to look at its receipts, and ends that question in every other one.
pub(super) async fn ask_about_receipts(workspaces: BTreeSet<Uuid>) -> laravel::Result<()> {
    with_admin_context(async move || {
        for workspace_id in &workspaces {
            let words = "Some saves do not fit the books.";
            open(
                *workspace_id,
                Asks::Receipts,
                "check_receipts",
                json!({}),
                words,
                RECEIPTS_KEY,
            )
            .await?;
        }
        let misfit = workspaces.iter().map(Uuid::to_string).collect::<Vec<_>>().join(",");
        db::query!(
            "UPDATE questions SET state = 'gone', updated_at = now()
             WHERE same_key = {RECEIPTS_KEY} AND state IN ('open', 'later')
               AND workspace_id <> ALL (string_to_array({misfit}, ',')::uuid[])"
        )
        .update()
        .await?;
        Ok(())
    })
    .await
}

/// A question as the page shows it.
#[derive(Debug, Serialize)]
pub(crate) struct Waiting {
    pub id: Uuid,
    pub asks: Asks,
    pub words: String,
    pub blanks: Value,
    /// When it was asked, or asked again.
    pub asked_at: Timestamp,
}

/// An account that the answer about a cost can name.
#[derive(Debug, Serialize, db::FromRow)]
pub(crate) struct Offered {
    pub id: Uuid,
    pub name: String,
}

/// The open questions of this business for this role, the oldest first, and after them the ones without an answer.
pub(crate) async fn waiting(workspace_id: Uuid, role: WorkspaceRole) -> laravel::Result<Vec<Waiting>> {
    let (who, for_right) = FOR;
    if !who.includes(role) {
        return Ok(Vec::new());
    }
    let rows: Vec<(Uuid, String, String, Value, Timestamp)> = db::query!(
        "SELECT id, kind, words, blanks, updated_at FROM questions
         WHERE workspace_id = {workspace_id} AND state = 'open' AND for_right = {for_right}
         ORDER BY cardinality(missing) = 0, created_at, id"
    )
    .select_as()
    .await?;
    // A kind without a card on this page is left to the page that has one.
    Ok(rows
        .into_iter()
        .filter_map(|(id, kind, words, blanks, asked_at)| {
            Asks::find(&kind).map(|asks| Waiting {
                id,
                asks,
                words,
                blanks,
                asked_at,
            })
        })
        .collect())
}

pub(crate) async fn offered_accounts(workspace_id: Uuid) -> laravel::Result<Vec<Offered>> {
    db::query!(
        "SELECT id, name FROM accounts
         WHERE workspace_id = {workspace_id} AND is_active AND account_type IN ('expense', 'cost_of_revenue')
         ORDER BY account_number, id"
    )
    .select_as()
    .await
}
