//! What the app does for a card.

pub(crate) mod answers;
pub(crate) mod books;
#[cfg(test)]
mod books_tests;
mod cost_save;
mod cost_words;
mod day_close;
mod day_fix;
pub(crate) mod day_rest;
pub mod day_show;
pub mod day_sum;
pub(crate) mod door;
pub(crate) mod evening;
pub mod kinds;
pub mod paper_rules;
mod question_answer;
pub mod receipts;
mod shop_save;
pub(crate) mod start_numbers;
mod undo;

use crate::models::WorkspaceRole;
use kinds::{Blank, Kind};

#[derive(Debug, Clone, Copy)]
pub(crate) enum Effect {
    /// Only shows something, and leaves no receipt.
    Show,
    /// Changes a setting.
    Set,
    /// Writes in the books.
    Book,
}

impl Effect {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Show => "show",
            Self::Set => "set",
            Self::Book => "book",
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum Who {
    Owner,
    MayBook,
    Member,
}

impl Who {
    pub fn includes(self, role: WorkspaceRole) -> bool {
        match self {
            Self::Owner => role == WorkspaceRole::Owner,
            Self::MayBook => role.can_post_journals(),
            Self::Member => true,
        }
    }
}

/// How a save of an action is taken back.
///
/// Decided: every action says it here, and an Undo matches it without a wildcard, so that no action can be taken back by
/// accident. The price is that a new action does not compile until it says it.
#[derive(Debug, Clone, Copy)]
pub(crate) enum TakenBack {
    /// As a cost: its entry is taken back, and its rows are marked.
    Cost,
    /// As the first numbers of a shop: their entry is taken back, and their rows are marked.
    Start,
    /// As a day: all its entries are taken back, and the day is open again.
    Day,
    /// As a fix: the day is again what it was before the fix.
    Fix,
    /// As an answer: it is forgotten, and its row stays.
    Answer,
    /// It can not be. The words say what to do instead.
    Never(&'static str),
}

impl TakenBack {
    pub fn is_possible(self) -> bool {
        match self {
            Self::Cost | Self::Start | Self::Day | Self::Fix | Self::Answer => true,
            Self::Never(_) => false,
        }
    }
}

/// An action as data.
#[derive(Debug)]
pub(crate) struct Listed {
    pub name: &'static str,
    pub version: i32,
    pub words: &'static str,
    pub blanks: &'static [Blank],
    pub effect: Effect,
    pub who: Who,
    pub taken_back: TakenBack,
}

/// The actions of the app. The door matches them without a wildcard, so an action without its function does not
/// compile.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Action {
    ShopSave,
    CostSave,
    DayClose,
    DayFix,
    DayRest,
    DayShow,
    StartNumbers,
    QuestionAnswer,
    Undo,
}

impl Action {
    const ALL: [Self; 9] = [
        Self::ShopSave,
        Self::CostSave,
        Self::StartNumbers,
        Self::DayClose,
        Self::DayFix,
        Self::DayRest,
        Self::DayShow,
        Self::QuestionAnswer,
        Self::Undo,
    ];

    pub fn listed(self) -> &'static Listed {
        match self {
            Self::ShopSave => &SHOP_SAVE,
            Self::CostSave => &COST_SAVE,
            Self::StartNumbers => &START_NUMBERS,
            Self::DayClose => &DAY_CLOSE,
            Self::DayFix => &DAY_FIX,
            Self::DayRest => &DAY_REST,
            Self::DayShow => &DAY_SHOW,
            Self::QuestionAnswer => &QUESTION_ANSWER,
            Self::Undo => &UNDO,
        }
    }

    pub fn find(name: &str, version: i32) -> Option<Self> {
        Self::ALL.into_iter().find(|action| {
            let listed = action.listed();
            listed.name == name && listed.version == version
        })
    }
}

const fn needed(name: &'static str, kind: Kind) -> Blank {
    Blank {
        name,
        kind,
        is_needed: true,
    }
}

const fn may_stay_empty(name: &'static str, kind: Kind) -> Blank {
    Blank {
        name,
        kind,
        is_needed: false,
    }
}

static SHOP_SAVE: Listed = Listed {
    name: "shop.save",
    version: 1,
    words: "Add or change a shop",
    blanks: &[
        // The shop to change. Empty makes a new one.
        may_stay_empty("shop", Kind::Shop),
        needed("name", Kind::Words { longest: 60 }),
        needed(
            "colour",
            Kind::Choice(&["amber", "blue", "green", "pink", "purple", "teal"]),
        ),
        needed("closes_at", Kind::Words { longest: 5 }),
        needed("open_days", Kind::Words { longest: 7 }),
        needed("drawer", Kind::YesNo),
        needed("box_at_home", Kind::YesNo),
        needed("gcash", Kind::YesNo),
        may_stay_empty("stays_in_drawer", Kind::Money),
        // The user who is asked at closing time.
        may_stay_empty("who_closes", Kind::Number),
    ],
    effect: Effect::Set,
    who: Who::Owner,
    // Decided: the first save made places and accounts that other shops and entries may use by now, so a shop is changed
    // and not taken back. The price is that the old values of a changed shop are typed again.
    taken_back: TakenBack::Never("A shop is not taken back. Change the shop instead."),
};

static COST_SAVE: Listed = Listed {
    name: "cost.save",
    version: 1,
    words: "Save a cost",
    blanks: &[
        needed("shop", Kind::Shop),
        needed("day", Kind::Day),
        needed("what", Kind::Words { longest: 120 }),
        needed("amount", Kind::Money),
        needed("paid_from", Kind::Place),
        may_stay_empty("who_got_it", Kind::Person),
    ],
    effect: Effect::Book,
    who: Who::MayBook,
    taken_back: TakenBack::Cost,
};

static START_NUMBERS: Listed = Listed {
    name: "start.numbers",
    version: 1,
    words: "Write what you have on the first day",
    blanks: &[
        needed("shop", Kind::Shop),
        needed("first_day", Kind::Day),
        // In every list an amount may stay empty: it is not known yet.
        may_stay_empty(
            "places",
            Kind::Lines(&[needed("place", Kind::Place), may_stay_empty("amount", Kind::Money)]),
        ),
        may_stay_empty(
            "owed_to_us",
            Kind::Lines(&[needed("person", Kind::Who), may_stay_empty("amount", Kind::Money)]),
        ),
        may_stay_empty(
            "we_owe",
            Kind::Lines(&[
                needed("person", Kind::Who),
                needed("what", Kind::Words { longest: 120 }),
                may_stay_empty("amount", Kind::Money),
            ]),
        ),
        may_stay_empty(
            "deposits",
            Kind::Lines(&[needed("person", Kind::Who), may_stay_empty("amount", Kind::Money)]),
        ),
    ],
    effect: Effect::Book,
    who: Who::MayBook,
    taken_back: TakenBack::Start,
};

static DAY_CLOSE: Listed = Listed {
    name: "day.close",
    version: 1,
    words: "Close the day",
    blanks: &[
        needed("shop", Kind::Shop),
        needed("day", Kind::Day),
        // Empty takes what the last saved day or the first numbers say.
        may_stay_empty("drawer_start", Kind::Money),
        // A shop with a drawer needs it.
        may_stay_empty("drawer_now", Kind::Money),
        // A line without a place means the drawer.
        may_stay_empty(
            "paid_out",
            Kind::Lines(&[
                needed("what", Kind::Words { longest: 120 }),
                needed("amount", Kind::Money),
                may_stay_empty("person", Kind::Who),
                may_stay_empty("from", Kind::Place),
            ]),
        ),
        may_stay_empty(
            "wallet_in",
            Kind::Lines(&[needed("place", Kind::Place), needed("amount", Kind::Money)]),
        ),
        may_stay_empty(
            "not_paid",
            Kind::Lines(&[needed("person", Kind::Who), needed("amount", Kind::Money)]),
        ),
        may_stay_empty(
            "old_debts_paid",
            Kind::Lines(&[
                needed("person", Kind::Who),
                needed("amount", Kind::Money),
                may_stay_empty("place", Kind::Place),
            ]),
        ),
        may_stay_empty("i_took", Kind::Money),
        may_stay_empty(
            "money_in_no_sale",
            Kind::Lines(&[
                needed("why", Kind::Choice(&["owner_put", "deposit", "borrowed"])),
                needed("amount", Kind::Money),
                may_stay_empty("person", Kind::Who),
                may_stay_empty("place", Kind::Place),
            ]),
        ),
        may_stay_empty("said_total", Kind::Money),
        may_stay_empty("stays_for_tomorrow", Kind::Money),
    ],
    effect: Effect::Book,
    who: Who::MayBook,
    taken_back: TakenBack::Day,
};

/// A line of the saved day, by the ID that `day.show` gives it. Empty adds a new line.
const LINE: Blank = may_stay_empty("line", Kind::Record);

static DAY_FIX: Listed = Listed {
    name: "day.fix",
    version: 1,
    words: "Fix the day",
    // Only what changes: an empty blank stays as it was saved. In a line, 0 takes the line out.
    blanks: &[
        needed("shop", Kind::Shop),
        needed("day", Kind::Day),
        may_stay_empty("drawer_now", Kind::Money),
        // A sale for the drawer that came after the count, and whether the total has it already.
        may_stay_empty("sale_after", Kind::Money),
        may_stay_empty("is_inside", Kind::YesNo),
        may_stay_empty(
            "paid_out",
            Kind::Lines(&[
                LINE,
                may_stay_empty("what", Kind::Words { longest: 120 }),
                may_stay_empty("amount", Kind::Money),
                may_stay_empty("person", Kind::Who),
                may_stay_empty("from", Kind::Place),
            ]),
        ),
        // The new number of a place.
        may_stay_empty(
            "wallet_in",
            Kind::Lines(&[needed("place", Kind::Place), needed("amount", Kind::Money)]),
        ),
        may_stay_empty(
            "not_paid",
            Kind::Lines(&[
                LINE,
                may_stay_empty("person", Kind::Who),
                may_stay_empty("amount", Kind::Money),
            ]),
        ),
        may_stay_empty(
            "old_debts_paid",
            Kind::Lines(&[
                LINE,
                may_stay_empty("person", Kind::Who),
                may_stay_empty("amount", Kind::Money),
                may_stay_empty("place", Kind::Place),
            ]),
        ),
        may_stay_empty("i_took", Kind::Money),
        may_stay_empty(
            "money_in_no_sale",
            Kind::Lines(&[
                LINE,
                may_stay_empty("why", Kind::Choice(&["owner_put", "deposit", "borrowed"])),
                may_stay_empty("amount", Kind::Money),
                may_stay_empty("person", Kind::Who),
                may_stay_empty("place", Kind::Place),
            ]),
        ),
        may_stay_empty("said_total", Kind::Money),
        may_stay_empty("stays_for_tomorrow", Kind::Money),
    ],
    effect: Effect::Book,
    who: Who::MayBook,
    taken_back: TakenBack::Fix,
};

static DAY_REST: Listed = Listed {
    name: "day.rest",
    version: 1,
    words: "We were closed",
    blanks: &[
        needed("shop", Kind::Shop),
        needed("day", Kind::Day),
        needed("how_often", Kind::Choice(&["once", "every_week"])),
    ],
    effect: Effect::Set,
    who: Who::MayBook,
    // Decided: a closing and a cost win over a rest day, so a wrong one needs no Undo. The price is that the open days of
    // the shop are changed on its own card.
    taken_back: TakenBack::Never("A rest day is not taken back. Close the day, or change the open days of the shop."),
};

static DAY_SHOW: Listed = Listed {
    name: "day.show",
    version: 1,
    words: "How was the day?",
    blanks: &[needed("shop", Kind::Shop), needed("day", Kind::Day)],
    effect: Effect::Show,
    who: Who::Member,
    taken_back: TakenBack::Never("This was only shown, so there is nothing to take back."),
};

static QUESTION_ANSWER: Listed = Listed {
    name: "question.answer",
    version: 1,
    words: "Answer a question",
    blanks: &[
        needed("question", Kind::Record),
        needed("account", Kind::Account),
        needed("holds", Kind::Choice(question_answer::HOLDS)),
    ],
    effect: Effect::Set,
    // The right of `cost.save`, which is the action behind every question that has an answer.
    who: Who::MayBook,
    taken_back: TakenBack::Answer,
};

static UNDO: Listed = Listed {
    name: "undo",
    version: 1,
    words: "Take back what was saved",
    blanks: &[
        // The receipt of the save. Its ID is also the repeat_key.
        needed("receipt", Kind::Record),
    ],
    effect: Effect::Book,
    who: Who::MayBook,
    // Decided: what an Undo took back is saved again with a new card, so that there is one way to book it. The price is
    // that it is typed again.
    taken_back: TakenBack::Never("An Undo is not taken back. Save it again instead."),
};
