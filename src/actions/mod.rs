//! What the app does for a card.

pub(crate) mod books;
#[cfg(test)]
mod books_tests;
mod cost_save;
mod cost_words;
pub mod day_sum;
pub(crate) mod door;
pub mod kinds;
pub mod receipts;
mod shop_save;
mod undo;

use crate::models::WorkspaceRole;
use kinds::{Blank, Kind};

#[derive(Debug, Clone, Copy)]
pub(crate) enum Effect {
    /// Changes a setting.
    Set,
    /// Writes in the books.
    Book,
}

impl Effect {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Set => "set",
            Self::Book => "book",
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum Who {
    Owner,
    WhoMayBook,
}

impl Who {
    pub fn includes(self, role: WorkspaceRole) -> bool {
        match self {
            Self::Owner => role == WorkspaceRole::Owner,
            Self::WhoMayBook => role.can_post_journals(),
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
    /// It can not be. The words say what to do instead.
    Never(&'static str),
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
    Undo,
}

impl Action {
    const ALL: [Self; 3] = [Self::ShopSave, Self::CostSave, Self::Undo];

    pub fn listed(self) -> &'static Listed {
        match self {
            Self::ShopSave => &SHOP_SAVE,
            Self::CostSave => &COST_SAVE,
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
    who: Who::WhoMayBook,
    taken_back: TakenBack::Cost,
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
    who: Who::WhoMayBook,
    // Decided: what an Undo took back is saved again with a new card, so that there is one way to book it. The price is
    // that it is typed again.
    taken_back: TakenBack::Never("An Undo is not taken back. Save it again instead."),
};
