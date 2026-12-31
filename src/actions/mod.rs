//! What the app does for a card.

pub(crate) mod books;
#[cfg(test)]
mod books_tests;
pub(crate) mod door;
pub mod kinds;
mod receipts;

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
pub(crate) enum Action {}

impl Action {
    const ALL: [Self; 0] = [];

    pub fn listed(self) -> &'static Listed {
        match self {}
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
