//! Answers a question of the app, and teaches it what some words mean.

use laravel::db;
use laravel::str::{self, Uuid};
use laravel::time::civil::Date;
use serde::Deserialize;
use serde_json::{Value, json};

use super::answers::{self, Asks, UnknownWord};
use super::cost_words::CostAccount;
use super::door::{Plan, Save, Work, Written};
use super::evening;
use super::kinds::{Blanks, NeedsBlank, name_key};
use super::receipts::Receipt;
use crate::accounting::date_in_timezone;

const ONCE: &str = "once";
const ALWAYS: &str = "always";
/// How long an answer holds.
pub(super) const HOLDS: &[&str] = &[ONCE, ALWAYS];

/// Decided: an answer changes what the app knows and no entry, because the person who saved the cost saw its account. The
/// price is that a cost which is saved already stays in Operating Expenses until somebody moves it.
pub(crate) struct QuestionAnswer {
    question_id: Uuid,
    account_id: Uuid,
    always: bool,
}

#[derive(db::FromRow)]
struct AskedRow {
    kind: String,
    blanks: Value,
    state: String,
}

impl Work for QuestionAnswer {
    type Plan = AnswerPlan;

    fn read(blanks: &Blanks) -> Result<Self, Vec<NeedsBlank>> {
        Ok(Self {
            question_id: blanks.id("question").expect("a needed blank"),
            account_id: blanks.id("account").expect("a needed blank"),
            always: blanks.words("holds").expect("a needed blank") == ALWAYS,
        })
    }

    fn own_key(&self) -> Option<String> {
        None
    }

    /// Decided: an answer holds the row of its question until it ends, so of two people who answer at once the second one
    /// is refused. The price is that a save with the same unknown words waits for the answer.
    async fn hold(&self, workspace_id: Uuid) -> laravel::Result<()> {
        hold_question(workspace_id, self.question_id).await
    }

    async fn same_again(&self, _workspace_id: Uuid) -> laravel::Result<Option<String>> {
        Ok(None)
    }

    fn books_on(&self) -> Option<Date> {
        None
    }

    async fn plan(self, workspace_id: Uuid) -> laravel::Result<AnswerPlan> {
        let question_id = self.question_id;
        let AskedRow { kind, blanks, state } = db::query!(
            "SELECT kind, blanks, state FROM questions WHERE workspace_id = {workspace_id} AND id = {question_id}"
        )
        .select_one_as()
        .await?
        .ok_or_else(|| laravel::Error::msg("This question is not in this business."))?;
        let no_answer = || laravel::Error::msg("This question is not answered here.");
        match Asks::find(&kind) {
            Some(Asks::CostWord) => {}
            Some(Asks::Receipts) | None => return Err(no_answer()),
        }
        if !["open", "later"].contains(&state.as_str()) {
            return Err(laravel::Error::msg("This question is answered already."));
        }
        let account_id = self.account_id;
        let account: CostAccount = db::query!(
            "SELECT id, account_number, name FROM accounts
             WHERE workspace_id = {workspace_id} AND id = {account_id} AND is_active
               AND account_type IN ('expense', 'cost_of_revenue')"
        )
        .select_one_as()
        .await?
        .ok_or_else(|| laravel::Error::msg("This account is not in this business, or takes no costs."))?;
        let (_, timezone) = evening::business(workspace_id).await?;
        Ok(AnswerPlan {
            question_id,
            their_words: blanks["what"].as_str().ok_or_else(no_answer)?.to_owned(),
            account,
            always: self.always,
            starts_on: date_in_timezone(laravel::now().timestamp(), &timezone),
        })
    }
}

async fn hold_question(workspace_id: Uuid, id: Uuid) -> laravel::Result<()> {
    db::query!("SELECT id FROM questions WHERE workspace_id = {workspace_id} AND id = {id} FOR UPDATE")
        .statement()
        .await?;
    Ok(())
}

pub(crate) struct AnswerPlan {
    question_id: Uuid,
    their_words: String,
    account: CostAccount,
    always: bool,
    starts_on: Date,
}

impl Plan for AnswerPlan {
    fn shown(&self) -> Value {
        json!({
            "what": self.their_words,
            "account": self.account.name,
            "holds": if self.always { ALWAYS } else { ONCE },
            "lines": [],
        })
    }

    fn closed_month(&self) -> Option<String> {
        None
    }

    async fn write(self, save: &Save) -> laravel::Result<Written> {
        let &Save {
            workspace_id,
            actor_user_id,
            receipt_id,
        } = save;
        let Self {
            question_id,
            their_words,
            account,
            always,
            starts_on,
        } = self;
        let (id, words_key, account_id) = (str::uuid(), name_key(&their_words), account.id);
        // The words are asked about again only when the account of the older answer takes no costs any more.
        db::query!(
            "UPDATE learned_answers SET taken_back_at = now()
             WHERE {always} AND workspace_id = {workspace_id} AND topic = 'account' AND words_key = {words_key}
               AND shop_id IS NULL AND always AND taken_back_at IS NULL"
        )
        .update()
        .await?;
        db::query!(
            "INSERT INTO learned_answers (
                 id, workspace_id, topic, their_words, words_key, account_id, always, starts_on, answered_by
             )
             VALUES (
                 {id}, {workspace_id}, 'account', {their_words}, {words_key}, {account_id}, {always}, {starts_on},
                 {actor_user_id}
             )"
        )
        .insert()
        .await?;
        let answer = json!({ "account": account_id, "holds": if always { ALWAYS } else { ONCE } });
        db::query!(
            "UPDATE questions
             SET state = 'done', later_until = NULL, answer = {answer}, answered_by = {actor_user_id},
                 receipt_id = {receipt_id}, updated_at = now()
             WHERE workspace_id = {workspace_id} AND id = {question_id}"
        )
        .update()
        .await?;
        Ok(Written {
            before: None,
            records: json!([
                { "type": "learned_answer", "id": id, "entries": 0 },
                { "type": "question", "id": question_id, "entries": 0 },
            ]),
            undoes: None,
        })
    }
}

#[derive(Deserialize)]
struct SavedId {
    id: Uuid,
}

/// The learned answer and the question of a receipt.
fn saved_ids(receipt: &Receipt) -> laravel::Result<(Uuid, Uuid)> {
    let [answer, question]: [SavedId; 2] = serde_json::from_value(receipt.records.clone())?;
    Ok((answer.id, question.id))
}

/// Makes every other answer to the question of this receipt wait until the transaction ends.
pub(super) async fn hold_saved(workspace_id: Uuid, receipt: &Receipt) -> laravel::Result<()> {
    let (_, question_id) = saved_ids(receipt)?;
    hold_question(workspace_id, question_id).await
}

/// An answer that can be forgotten.
#[derive(db::FromRow)]
pub(super) struct StandingAnswer {
    id: Uuid,
    pub their_words: String,
    pub starts_on: Date,
    pub currency: String,
    is_taken_back: bool,
}

impl StandingAnswer {
    pub async fn of(workspace_id: Uuid, receipt: &Receipt) -> laravel::Result<Self> {
        let (id, _) = saved_ids(receipt)?;
        let answer: Self = db::query!(
            "SELECT l.id, l.their_words, l.starts_on, w.functional_currency AS currency,
                    l.taken_back_at IS NOT NULL AS is_taken_back
             FROM learned_answers l
             JOIN workspaces w ON w.id = l.workspace_id
             WHERE l.workspace_id = {workspace_id} AND l.id = {id}"
        )
        .select_one_as()
        .await?
        .ok_or_else(|| laravel::Error::msg("The answer of this receipt is gone"))?;
        if answer.is_taken_back {
            return Err(laravel::Error::msg("A newer answer took the place of this one."));
        }
        Ok(answer)
    }

    /// Decided: what is forgotten is asked again at once, unless another answer about the same words holds always. The
    /// price is a question about words that may never come again.
    pub async fn take_back(self, save: &Save, undoes: Uuid) -> laravel::Result<Written> {
        let (workspace_id, id) = (save.workspace_id, self.id);
        db::query!(
            "UPDATE learned_answers SET taken_back_at = now() WHERE workspace_id = {workspace_id} AND id = {id}"
        )
        .update()
        .await?;
        answers::ask_about(workspace_id, [&UnknownWord(self.their_words)]).await?;
        Ok(Written {
            before: Some(json!({ "taken_back_at": null })),
            records: json!([{ "type": "learned_answer", "id": id, "entries": 0 }]),
            undoes: Some(undoes),
        })
    }
}
