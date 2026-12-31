//! What the app does for a card.

pub(crate) mod books;
#[cfg(test)]
mod books_tests;
mod cost_save;
mod cost_words;
pub(crate) mod door;
pub mod kinds;
mod receipts;
mod shop_save;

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

/// An action as data.
#[derive(Debug)]
pub(crate) struct Listed {
    pub name: &'static str,
    pub version: i32,
    pub words: &'static str,
    pub blanks: &'static [Blank],
    pub effect: Effect,
    pub who: Who,
}

/// The actions of the app. The door matches them without a wildcard, so an action without its function does not
/// compile.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Action {
    ShopSave,
    CostSave,
}

impl Action {
    const ALL: [Self; 2] = [Self::ShopSave, Self::CostSave];

    pub fn listed(self) -> &'static Listed {
        match self {
            Self::ShopSave => &SHOP_SAVE,
            Self::CostSave => &COST_SAVE,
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
};
