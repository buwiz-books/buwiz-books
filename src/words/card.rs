//! What a checked sentence puts on the card, by the table "What a line of the answer puts on the card" in
//! docs/plans/blueprint/steps/step-1.md. It turns the names of the short lists into people and places.

use laravel::numeric::Decimal;
use serde::Serialize;

use super::lost_names::ask_about_lost_names;
use super::names::{Found, Names};
use super::numbers::{Ask, Cut, Number, NumberName, Reading};
use super::slip::{Blank, Checked, GoesTo, Person, Question, SlipAction, Told};
use crate::actions::day_sum::DRAWER;

/// More words than the name of a person or of a cost has. So no card keeps a whole sentence.
const MOST_WORDS: usize = 5;

/// A person as a blank takes one: the ID, or the name of somebody new.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(untagged)]
pub enum Who<Id> {
    Known(Id),
    /// The person is made when the card is saved.
    New(String),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Goes<Id> {
    DrawerNow,
    /// Without a place it was paid from the drawer.
    PaidOut {
        what: String,
        person: Option<Who<Id>>,
        from: Option<Id>,
    },
    WalletIn {
        place: Id,
    },
    NotPaid {
        person: Who<Id>,
    },
    /// Without a place it was paid into the drawer.
    OldDebtPaid {
        person: Who<Id>,
        place: Option<Id>,
    },
    ITook,
    StaysForTomorrow,
    SaidTotal,
    CostTotal {
        what: String,
        person: Option<Id>,
        from: Id,
    },
}

/// What the sentence multiplies, for the question "3 times 400 is 1,200?".
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Times {
    pub count: i64,
    pub each: String,
    pub total: String,
}

/// What is clear about a number that waits. With two people or two places the person picks one.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Known<Id> {
    pub goes_to: Option<GoesTo>,
    pub what: Option<String>,
    pub people: Vec<Who<Id>>,
    pub places: Vec<Id>,
}

/// A number that waits for the person, in the words of the sentence.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Open<Id> {
    /// It stays the same while other numbers get their answer. A sentence can have the same number twice.
    pub name: String,
    pub number: String,
    pub why: Question,
    /// The amounts that it can be. Empty when our code reads none.
    pub amounts: Vec<String>,
    pub times: Option<Times>,
    pub known: Known<Id>,
}

/// Every number of the sentence once.
#[derive(Debug, Clone, PartialEq)]
pub struct Card<Id> {
    pub is_a_cost: bool,
    pub filled: Vec<(Decimal, Goes<Id>)>,
    pub open: Vec<Open<Id>>,
    pub not_money: Vec<String>,
    pub taken_back: Vec<String>,
    /// Words for one that are most likely no number.
    pub weak: Vec<String>,
}

/// A number on its way to the card: with its line, or with the reason why it waits.
pub(super) struct Placed<Id> {
    pub number: NumberName,
    pub goes: Result<(Decimal, Goes<Id>), Question>,
    pub known: Known<Id>,
}

impl<Id: Copy + PartialEq> Card<Id> {
    pub fn of(cut: &Cut, names: &Names<Id>, found: &Found<Id>, checked: &Checked) -> Self {
        let number = |name: NumberName| -> &Number {
            let number = cut.numbers().find(|number| number.name == name);
            number.expect("the check only names numbers of the sentence")
        };
        let shown = |names: &[NumberName]| names.iter().map(|name| number(*name).shown().to_owned()).collect();
        let filled = checked.filled.iter().map(|line| Placed {
            number: line.number,
            goes: goes(&line.blank, names, found).map(|goes| (line.amount.value().clone(), goes)),
            known: known(&line.blank, names, found),
        });
        let open = checked.open.iter().map(|open| Placed {
            number: open.number,
            goes: Err(open.why),
            known: told(open.why, open.told.as_ref(), names, found),
        });
        let mut placed: Vec<Placed<Id>> = filled.chain(open).collect();
        placed.sort_by_key(|one| one.number);
        ask_about_lost_names(cut, names, found, &mut placed);
        let (mut filled, mut open) = (Vec::new(), Vec::new());
        for Placed {
            number: name,
            goes,
            known,
        } in placed
        {
            match goes {
                Ok(line) => filled.push(line),
                Err(why) => open.push(Open::of(number(name), why, known)),
            }
        }
        Self {
            is_a_cost: checked.action == SlipAction::CostSave,
            filled,
            open,
            not_money: shown(&checked.not_money),
            taken_back: shown(&checked.taken_back),
            weak: shown(&checked.weak),
        }
    }

    /// The people whom a save of this card makes, also when their number still waits.
    pub fn new_people(&self) -> Vec<&str> {
        let filled = self.filled.iter().filter_map(|(_, goes)| match goes {
            Goes::PaidOut { person, .. } => person.as_ref(),
            Goes::NotPaid { person } | Goes::OldDebtPaid { person, .. } => Some(person),
            Goes::DrawerNow
            | Goes::WalletIn { .. }
            | Goes::ITook
            | Goes::StaysForTomorrow
            | Goes::SaidTotal
            | Goes::CostTotal { .. } => None,
        });
        let waiting = self.open.iter().flat_map(|open| &open.known.people);
        let new = filled.chain(waiting).filter_map(|who| match who {
            Who::New(name) => Some(name.as_str()),
            Who::Known(_) => None,
        });
        new.collect()
    }

    pub fn may_be_saved(&self) -> bool {
        self.open.is_empty() && !self.filled.is_empty()
    }
}

fn goes<Id: Copy + PartialEq>(blank: &Blank, names: &Names<Id>, found: &Found<Id>) -> Result<Goes<Id>, Question> {
    let who = |person: &Person| who(person, names, found);
    let who_if_any = |person: &Option<Person>| person.as_ref().map(who).transpose();
    let place = |words: &str| match found.place(words) {
        [id] => Ok(*id),
        _ => Err(Question::WhichPlace),
    };
    let other_than_the_drawer = |words: &Option<String>| match words.as_deref() {
        None | Some(DRAWER) => Ok(None),
        Some(words) => place(words).map(Some),
    };
    Ok(match blank {
        Blank::DrawerNow => Goes::DrawerNow,
        Blank::PaidOut { what, person, from, .. } => Goes::PaidOut {
            what: short(what).ok_or(Question::What)?,
            person: who_if_any(person)?,
            from: other_than_the_drawer(from)?,
        },
        Blank::WalletIn { place: words } => Goes::WalletIn { place: place(words)? },
        Blank::NotPaid { person } => Goes::NotPaid { person: who(person)? },
        Blank::OldDebtPaid { person, place: words } => Goes::OldDebtPaid {
            person: who(person)?,
            place: other_than_the_drawer(words)?,
        },
        Blank::ITook => Goes::ITook,
        Blank::StaysForTomorrow => Goes::StaysForTomorrow,
        Blank::SaidTotal => Goes::SaidTotal,
        Blank::CostTotal { what, person, from, .. } => Goes::CostTotal {
            what: short(what).ok_or(Question::What)?,
            person: match who_if_any(person)? {
                None => None,
                Some(Who::Known(id)) => Some(id),
                // A cost names only people whom the business has.
                Some(Who::New(_)) => return Err(Question::Who),
            },
            from: place(from)?,
        },
    })
}

/// What the answer says about a number that our check does not take. Where it goes counts only when something is missing
/// in the line, and not when the check says that the line itself can be wrong.
fn told<Id: Copy + PartialEq>(why: Question, told: Option<&Told>, names: &Names<Id>, found: &Found<Id>) -> Known<Id> {
    let is_sure = matches!(why, Question::What | Question::Who | Question::WhichPlace);
    let people = told.map_or(&[][..], |told| &told.people);
    Known {
        goes_to: told.filter(|_| is_sure).map(|told| told.goes_to),
        what: told.and_then(|told| short(&told.what)).filter(|what| !what.is_empty()),
        people: people
            .iter()
            .flat_map(|person| everybody(person, names, found))
            .collect(),
        places: Vec::new(),
    }
}

/// What this line says, also when something in it is not clear.
fn known<Id: Copy + PartialEq>(blank: &Blank, names: &Names<Id>, found: &Found<Id>) -> Known<Id> {
    let (goes_to, what, person, place) = match blank {
        Blank::DrawerNow => (GoesTo::DrawerNow, None, None, None),
        Blank::PaidOut { what, person, from, .. } => (GoesTo::PaidOut, Some(what), person.as_ref(), from.as_deref()),
        Blank::WalletIn { place } => (GoesTo::WalletIn, None, None, Some(place.as_str())),
        Blank::NotPaid { person } => (GoesTo::NotPaid, None, Some(person), None),
        Blank::OldDebtPaid { person, place } => (GoesTo::OldDebtsPaid, None, Some(person), place.as_deref()),
        Blank::ITook => (GoesTo::ITook, None, None, None),
        Blank::StaysForTomorrow => (GoesTo::StaysForTomorrow, None, None, None),
        Blank::SaidTotal => (GoesTo::SaidTotal, None, None, None),
        Blank::CostTotal { what, person, from, .. } => {
            (GoesTo::CostTotal, Some(what), person.as_ref(), Some(from.as_str()))
        }
    };
    let mut people = person.map_or_else(Vec::new, |person| everybody(person, names, found));
    if goes_to == GoesTo::CostTotal {
        people.retain(|who| matches!(who, Who::Known(_)));
    }
    let place = place.filter(|words| *words != DRAWER);
    Known {
        goes_to: Some(goes_to),
        what: what.and_then(|words| short(words)),
        people,
        places: place.map_or_else(Vec::new, |words| found.place(words).to_vec()),
    }
}

fn short(words: &str) -> Option<String> {
    (words.split_whitespace().count() <= MOST_WORDS).then(|| words.to_owned())
}

/// Decided: a name that fits two people is a question, also when the answer calls it new, so that no person is chosen or
/// made twice by a guess. The price is one tap for a business with two people of the same name.
fn who<Id: Copy + PartialEq>(person: &Person, names: &Names<Id>, found: &Found<Id>) -> Result<Who<Id>, Question> {
    match everybody(person, names, found).as_slice() {
        [who] => Ok(who.clone()),
        _ => Err(Question::Who),
    }
}

/// Everybody of the business whom these words fit, or else somebody new.
fn everybody<Id: Copy + PartialEq>(person: &Person, names: &Names<Id>, found: &Found<Id>) -> Vec<Who<Id>> {
    let (ids, new) = match person {
        Person::Known(words) => (found.person(words).to_vec(), None),
        Person::New(words) => (names.person(words), short(words)),
    };
    if ids.is_empty() {
        return new.map(Who::New).into_iter().collect();
    }
    ids.into_iter().map(Who::Known).collect()
}

impl<Id> Open<Id> {
    fn of(number: &Number, why: Question, known: Known<Id>) -> Self {
        let (amounts, times) = match &number.reading {
            Reading::One(amount) | Reading::Weak(amount) => (vec![amount.value()], None),
            Reading::Choose([first, second]) => (vec![first.value(), second.value()], None),
            // One number fills one blank, so two numbers in one are typed.
            Reading::Apart { joined, .. } => (vec![joined.value()], None),
            Reading::Ask(Ask::Times { count, each, total }) => (
                vec![total.value(), each.value()],
                Some(Times {
                    count: *count,
                    each: money_as_typed(each.value()),
                    total: money_as_typed(total.value()),
                }),
            ),
            Reading::Ask(Ask::IsItMoney | Ask::Amount) | Reading::NotMoney(_) => (Vec::new(), None),
        };
        Self {
            name: number.name.to_string(),
            number: number.shown().to_owned(),
            why,
            amounts: amounts.into_iter().map(money_as_typed).collect(),
            times,
            known,
        }
    }
}

/// An amount as a person types it in a box, such as "3,270" and "90.5".
pub fn money_as_typed(amount: &Decimal) -> String {
    let text = amount.normalized().to_string();
    let (whole, decimals) = text
        .split_once('.')
        .map_or((text.as_str(), None), |(whole, decimals)| (whole, Some(decimals)));
    let mut grouped = String::new();
    for (position, digit) in whole.chars().enumerate() {
        if position > 0 && (whole.len() - position).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(digit);
    }
    match decimals {
        Some(decimals) => format!("{grouped}.{decimals}"),
        None => grouped,
    }
}
