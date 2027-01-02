//! The one way in for every change that a card makes. It checks in one order, and then the work, its entries and the
//! receipt are one transaction.

use std::collections::BTreeMap;
use std::fmt;

use laravel::db::DatabaseError;
use laravel::http::StatusCode;
use laravel::str::{self, Uuid};
use laravel::time::civil::Date;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::cost_save::CostSave;
use super::day_close::DayClose;
use super::day_fix::DayFix;
use super::day_rest::DayRest;
use super::day_show;
use super::kinds::{Blanks, NeedsBlank};
use super::question_answer::QuestionAnswer;
use super::receipts::{self, NewReceipt, Receipt};
use super::shop_save::ShopSave;
use super::start_numbers::StartNumbers;
use super::undo::Undo;
use super::{Action, Listed};
use crate::accounting::PeriodCloseService;
use crate::batch_item::refusal_message;
use crate::lock_order::lock_action_key;
use crate::migration::write_authority::assert_operational_write_allowed;
use crate::models::{WorkspaceMember, WorkspaceRole};
use crate::tenancy::with_workspace_context;

/// One knock at the door.
#[derive(Debug, Deserialize)]
pub(crate) struct Act {
    pub action: String,
    pub version: i32,
    /// Made by the phone before it sends, so a second press books nothing.
    pub repeat_key: String,
    /// False only looks: the same checks and the same sum, and nothing is written.
    pub save: bool,
    /// The hash of what the person saw before they pressed Save.
    #[serde(default)]
    pub seen_hash: Option<String>,
    pub blanks: Map<String, Value>,
    #[serde(default)]
    pub answers: Answers,
}

/// What the person answered to the questions of the door.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct Answers {
    /// The same thing is saved already, and this is another one.
    pub another_one: bool,
    /// The month is closed, and this is written today.
    pub write_today: bool,
    /// What the person says about a gap of 100 or more.
    pub gap: Option<String>,
    /// For each person whose old debt nobody wrote down yet: whether they owed it from before.
    pub owed_before: BTreeMap<String, bool>,
}

/// All answers except `Done` write nothing.
///
/// Decided: every other answer leaves the transaction as an error, so that what a save made on its way, such as the row
/// of a day, is rolled back. The price is that an action can not keep anything when it only asks.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "answer", rename_all = "snake_case")]
pub(crate) enum Answer {
    Ready {
        #[serde(flatten)]
        shown: Value,
        seen_hash: String,
    },
    /// What an action that only shows was asked for.
    Shown {
        #[serde(flatten)]
        shown: Value,
    },
    Done {
        receipt: Receipt,
    },
    AlreadyDone {
        receipt: Receipt,
    },
    AlreadyTakenBack {
        receipt: Receipt,
    },
    NeedsBlank {
        blanks: Vec<NeedsBlank>,
    },
    Question {
        #[serde(flatten)]
        question: Question,
    },
    Refused {
        why: String,
        /// What is saved under the same key.
        #[serde(skip_serializing_if = "Option::is_none")]
        receipt: Option<Receipt>,
        /// The saved day that takes this change as a fix.
        #[serde(skip_serializing_if = "Option::is_none")]
        fix_day: Option<DayToFix>,
    },
}

/// What a page needs to offer "Fix the day".
#[derive(Debug, Clone, Serialize)]
pub(crate) struct DayToFix {
    pub shop: Uuid,
    pub day: Date,
}

impl fmt::Display for Answer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("an answer of the door that writes nothing")
    }
}

impl std::error::Error for Answer {}

impl Answer {
    pub fn asks(question: Question) -> laravel::Error {
        Self::Question { question }.into()
    }

    pub fn refused(why: String) -> Self {
        Self::Refused {
            why,
            receipt: None,
            fix_day: None,
        }
    }

    pub fn needs(name: &'static str, why: impl Into<String>) -> laravel::Error {
        let blanks = vec![NeedsBlank::new(name, why)];
        Self::NeedsBlank { blanks }.into()
    }

    fn or_roll_back(self) -> laravel::Result<Self> {
        match self {
            Self::Done { .. } | Self::Shown { .. } => Ok(self),
            Self::Ready { .. }
            | Self::AlreadyDone { .. }
            | Self::AlreadyTakenBack { .. }
            | Self::NeedsBlank { .. }
            | Self::Question { .. }
            | Self::Refused { .. } => Err(self.into()),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "question", rename_all = "snake_case")]
pub(crate) enum Question {
    /// The answer is `another_one`.
    AnotherOne { words: String },
    /// The answer is `write_today`.
    ClosedMonth { words: String },
    /// The answer is the new `seen_hash`.
    LookAgain {
        words: String,
        #[serde(flatten)]
        shown: Value,
        seen_hash: String,
    },
    /// The answer is `gap`: a few words about it.
    Gap { words: String },
    /// The answer is `owed_before`: yes or no under `person`.
    OwedBefore { person: String, words: String },
    /// No answer helps: a number in a blank has to change.
    CheckNumbers { words: String },
}

/// What an action does behind the door. The door calls the functions in this order.
pub(crate) trait Work: Sized {
    type Plan: Plan;

    /// The blanks as the action needs them. It looks only at their form.
    fn read(blanks: &Blanks) -> Result<Self, Vec<NeedsBlank>>;

    /// Takes the answers of the person. Only an action with questions of its own needs them.
    fn hear(&mut self, _answers: &Answers) {}

    /// Another action that these blanks do a part of, so that the person needs its right too.
    fn also_does(&self) -> Option<Action> {
        None
    }

    /// The only `repeat_key` that the action takes. None takes the key that the phone made.
    fn own_key(&self) -> Option<String>;

    /// Takes the locks that come after the token of the key, as `lock_order` says. Only for a save.
    async fn hold(&self, workspace_id: Uuid) -> laravel::Result<()>;

    /// Refuses, before every question, what a saved day does not take any more. The error is an `Answer`.
    async fn still_open(&self, _workspace_id: Uuid) -> laravel::Result<()> {
        Ok(())
    }

    /// The words of the question whether this is the same thing again.
    async fn same_again(&self, workspace_id: Uuid) -> laravel::Result<Option<String>>;

    /// The day of what it writes in the books, when a closed month refuses it. An action that a closed month only asks
    /// about has none, and says it in `Plan::closed_month`.
    fn books_on(&self) -> Option<Date>;

    /// Looks everything up and does the sum. An error is an `Answer`, or else the reason of a refusal.
    async fn plan(self, workspace_id: Uuid) -> laravel::Result<Self::Plan>;
}

pub(crate) trait Plan {
    /// What the person sees before they press Save, as an object with `lines`.
    fn shown(&self) -> Value;

    /// The words of the question whether it is written today, because its month is closed.
    fn closed_month(&self) -> Option<String>;

    async fn write(self, save: &Save) -> laravel::Result<Written>;
}

/// Whose save it is, and the receipt that it will have.
pub(crate) struct Save {
    pub workspace_id: Uuid,
    pub actor_user_id: i64,
    pub receipt_id: Uuid,
}

pub(crate) struct Written {
    pub before: Option<Value>,
    pub records: Value,
    /// The receipt that this save takes back.
    pub undoes: Option<Uuid>,
}

pub(crate) async fn knock(
    workspace_id: Uuid,
    actor_user_id: i64,
    role: WorkspaceRole,
    act: Act,
) -> laravel::Result<Answer> {
    let Some(action) = Action::find(&act.action, act.version) else {
        laravel::abort!(422, "The app does not know this action. Reload the page and try again.");
    };
    if !(8..=120).contains(&act.repeat_key.len()) || !act.repeat_key.bytes().all(|byte| byte.is_ascii_graphic()) {
        laravel::abort!(
            422,
            "The repeat_key needs 8 to 120 letters, digits or signs, without spaces."
        );
    }
    let listed = action.listed();
    if let Some(unknown) = act
        .blanks
        .keys()
        .find(|name| listed.blanks.iter().all(|blank| blank.name != *name))
    {
        laravel::abort!(422, "The action {} has no blank '{unknown}'", listed.name);
    }

    let answer = with_workspace_context(workspace_id, Some(actor_user_id), role, async move |_| {
        // On the heap, because each action has a large future of its own.
        let answer = match action {
            Action::ShopSave => Box::pin(open::<ShopSave>(workspace_id, actor_user_id, role, listed, &act)).await,
            Action::CostSave => Box::pin(open::<CostSave>(workspace_id, actor_user_id, role, listed, &act)).await,
            Action::StartNumbers => {
                Box::pin(open::<StartNumbers>(workspace_id, actor_user_id, role, listed, &act)).await
            }
            Action::DayClose => Box::pin(open::<DayClose>(workspace_id, actor_user_id, role, listed, &act)).await,
            Action::DayFix => Box::pin(open::<DayFix>(workspace_id, actor_user_id, role, listed, &act)).await,
            Action::DayRest => Box::pin(open::<DayRest>(workspace_id, actor_user_id, role, listed, &act)).await,
            Action::DayShow => Box::pin(show_day(workspace_id, actor_user_id, role, listed, &act)).await,
            Action::QuestionAnswer => {
                Box::pin(open::<QuestionAnswer>(workspace_id, actor_user_id, role, listed, &act)).await
            }
            Action::Undo => Box::pin(open::<Undo>(workspace_id, actor_user_id, role, listed, &act)).await,
        };
        answer?.or_roll_back()
    })
    .await;
    let error = match answer {
        Ok(answer) => return Ok(answer),
        Err(error) => error,
    };
    if let Some(answer) = error.downcast_ref::<Answer>() {
        return Ok(answer.clone());
    }
    // An error that has a status keeps it: no right, or a business that is being moved.
    if error.status() != StatusCode::INTERNAL_SERVER_ERROR {
        return Err(error);
    }
    // The transaction is rolled back, so a refusal in the middle of the work leaves nothing either.
    refusal_message(error).map(Answer::refused)
}

/// Why nothing new is saved on a day in a closed month.
pub(crate) fn closed_month(closed: Date) -> String {
    format!("The books are closed until {closed}. Choose a later day, or ask the person who closed them.")
}

/// The question for an entry whose own day is in a closed month.
pub(crate) fn write_this_today(closed: Date, today: Date, tax_day: Option<Date>) -> String {
    format!(
        "The books are closed until {closed}. Write this today, {today}? It still counts for tax on {}.",
        tax_day.unwrap_or(today),
    )
}

/// Decided: an action that only shows does not use its key and leaves no receipt, and every member may ask, also while a move from
/// another program holds up the saves. The price is that the door has a second, shorter way through.
async fn show_day(
    workspace_id: Uuid,
    actor_user_id: i64,
    role: WorkspaceRole,
    listed: &'static Listed,
    act: &Act,
) -> laravel::Result<Answer> {
    assert_may(workspace_id, actor_user_id, role, listed).await?;
    let blanks = match Blanks::fill(listed.blanks, &act.blanks) {
        Ok(blanks) => blanks,
        Err(blanks) => return Ok(Answer::NeedsBlank { blanks }),
    };
    let shown = day_show::show(workspace_id, &blanks).await?;
    Ok(Answer::Shown { shown })
}

/// Holds the role of the member until the transaction ends.
async fn assert_may(
    workspace_id: Uuid,
    actor_user_id: i64,
    role: WorkspaceRole,
    listed: &Listed,
) -> laravel::Result<()> {
    if let Err(error) = WorkspaceMember::hold_role(workspace_id, actor_user_id, role).await {
        if error.is::<DatabaseError>() {
            return Err(error);
        }
        laravel::abort!(403, "{error}");
    }
    if !listed.who.includes(role) {
        laravel::abort!(403, "Your role can not do this: {}", listed.words);
    }
    Ok(())
}

async fn open<W: Work>(
    workspace_id: Uuid,
    actor_user_id: i64,
    role: WorkspaceRole,
    listed: &'static Listed,
    act: &Act,
) -> laravel::Result<Answer> {
    // Decided: the member and the role are held until the save ends, and a look takes these two shared locks too, so that
    // it gives the same answer as a save. The price is that it waits while a move from another program changes its state,
    // or while the role of this member changes.
    assert_operational_write_allowed(workspace_id).await?;
    assert_may(workspace_id, actor_user_id, role, listed).await?;

    let blanks = match Blanks::fill(listed.blanks, &act.blanks) {
        Ok(blanks) => blanks,
        Err(blanks) => return Ok(Answer::NeedsBlank { blanks }),
    };
    let mut work = match W::read(&blanks) {
        Ok(work) => work,
        Err(blanks) => return Ok(Answer::NeedsBlank { blanks }),
    };

    if let Some(other) = work.also_does() {
        assert_may(workspace_id, actor_user_id, role, other.listed()).await?;
    }
    work.hear(&act.answers);

    if let Some(own_key) = work.own_key()
        && own_key != act.repeat_key
    {
        laravel::abort!(422, "The repeat_key of this action is {own_key}");
    }

    // Decided: only a save takes the token of the key, the locks of the work and the workspace row. A look reads what is
    // committed, so it does not wait behind a long import. The price is that a look can be old by the time of the save,
    // which checks everything again and then asks.
    if act.save {
        lock_action_key(workspace_id, &format!("{}:{}", listed.name, act.repeat_key)).await?;
    }
    let request_hash = receipts::request_hash(listed, &blanks)?;
    if let Some(receipt) = receipts::find(workspace_id, listed.name, &act.repeat_key).await? {
        return Ok(if receipt.request_hash != request_hash {
            Answer::Refused {
                why: "This was saved before, with other values. Nothing was changed.".into(),
                receipt: Some(receipt),
                fix_day: None,
            }
        } else if receipt.is_taken_back {
            Answer::AlreadyTakenBack { receipt }
        } else {
            Answer::AlreadyDone { receipt }
        });
    }
    if act.save {
        work.hold(workspace_id).await?;
    }
    work.still_open(workspace_id).await?;
    if !act.answers.another_one
        && let Some(words) = work.same_again(workspace_id).await?
    {
        let question = Question::AnotherOne { words };
        return Ok(Answer::Question { question });
    }

    if let Some(day) = work.books_on() {
        if act.save {
            PeriodCloseService::lock_workspace_for_share(workspace_id).await?;
        }
        if let Some(closed) = PeriodCloseService::closed_through(workspace_id).await?
            && day <= closed
        {
            return Ok(Answer::refused(closed_month(closed)));
        }
    }

    let plan = work.plan(workspace_id).await?;
    if !act.answers.write_today
        && let Some(words) = plan.closed_month()
    {
        let question = Question::ClosedMonth { words };
        return Ok(Answer::Question { question });
    }
    let shown = plan.shown();
    let seen_hash = receipts::hash(&(&request_hash, &shown))?;
    if !act.save {
        return Ok(Answer::Ready { shown, seen_hash });
    }

    // Decided: a save without a `seen_hash` counts as not looked at, so it is asked and not saved. The price is that a
    // program has to look first, too.
    if act.seen_hash.as_ref() != Some(&seen_hash) {
        let question = Question::LookAgain {
            words: "This is not what you saw before. Look at it, and save again.".into(),
            shown,
            seen_hash,
        };
        return Ok(Answer::Question { question });
    }

    let save = Save {
        workspace_id,
        actor_user_id,
        receipt_id: str::uuid(),
    };
    let Written {
        before,
        records,
        undoes,
    } = plan.write(&save).await?;
    let receipt = NewReceipt {
        id: save.receipt_id,
        repeat_key: &act.repeat_key,
        request_hash: &request_hash,
        blanks: &blanks,
        before,
        records,
        undoes,
    };
    let receipt = receipts::write(workspace_id, actor_user_id, listed, receipt).await?;
    Ok(Answer::Done { receipt })
}
