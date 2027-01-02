//! What a checked sentence puts on the card, by the table "What a line of the answer puts on the card" in
//! docs/plans/blueprint/steps/step-1.md. It turns the names of the short lists into people and places.

use laravel::numeric::Decimal;
use serde::Serialize;

use super::names::{Found, Names};
use super::numbers::{Ask, Cut, Number, NumberName, Reading};
use super::slip::{Blank, Checked, Person, Question, SlipAction};
use crate::actions::day_sum::DRAWER;

/// More words than the name of a person or of a cost has. So no card keeps a whole sentence.
const MOST_WORDS: usize = 5;

#[derive(Debug, Clone, PartialEq)]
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

/// A number that waits for the person, in the words of the sentence.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Open {
    pub number: String,
    pub why: Question,
    /// The amounts that it can be. Empty when our code reads none.
    pub amounts: Vec<String>,
    pub times: Option<Times>,
}

/// Every number of the sentence once.
#[derive(Debug, Clone, PartialEq)]
pub struct Card<Id> {
    pub is_a_cost: bool,
    pub filled: Vec<(Decimal, Goes<Id>)>,
    pub open: Vec<Open>,
    pub not_money: Vec<String>,
    pub taken_back: Vec<String>,
    /// Words for one that are most likely no number.
    pub weak: Vec<String>,
}

impl<Id: Copy + PartialEq> Card<Id> {
    pub fn of(cut: &Cut, names: &Names<Id>, found: &Found<Id>, checked: &Checked) -> Self {
        let number = |name: NumberName| -> &Number {
            let number = cut.numbers().find(|number| number.name == name);
            number.expect("the check only names numbers of the sentence")
        };
        let shown = |names: &[NumberName]| names.iter().map(|name| number(*name).shown().to_owned()).collect();
        let mut filled = Vec::new();
        let mut open: Vec<(NumberName, Question)> = checked.open.iter().map(|open| (open.number, open.why)).collect();
        for line in &checked.filled {
            match goes(&line.blank, names, found) {
                Ok(goes) => filled.push((line.amount.value().clone(), goes)),
                Err(why) => open.push((line.number, why)),
            }
        }
        open.sort_by_key(|(name, _)| *name);
        Self {
            is_a_cost: checked.action == SlipAction::CostSave,
            filled,
            open: open
                .into_iter()
                .map(|(name, why)| Open::of(number(name), why))
                .collect(),
            not_money: shown(&checked.not_money),
            taken_back: shown(&checked.taken_back),
            weak: shown(&checked.weak),
        }
    }

    /// The people whom a save of this card makes.
    pub fn new_people(&self) -> Vec<&str> {
        let people = self.filled.iter().filter_map(|(_, goes)| match goes {
            Goes::PaidOut { person: Some(who), .. }
            | Goes::NotPaid { person: who }
            | Goes::OldDebtPaid { person: who, .. } => match who {
                Who::New(name) => Some(name.as_str()),
                Who::Known(_) => None,
            },
            Goes::PaidOut { person: None, .. }
            | Goes::DrawerNow
            | Goes::WalletIn { .. }
            | Goes::ITook
            | Goes::StaysForTomorrow
            | Goes::SaidTotal
            | Goes::CostTotal { .. } => None,
        });
        people.collect()
    }

    pub fn may_be_saved(&self) -> bool {
        self.open.is_empty() && !self.filled.is_empty()
    }
}

fn goes<Id: Copy + PartialEq>(blank: &Blank, names: &Names<Id>, found: &Found<Id>) -> Result<Goes<Id>, Question> {
    let who = |person: &Person| who(person, names, found);
    let who_if_any = |person: &Option<Person>| person.as_ref().map(&who).transpose();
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

fn short(words: &str) -> Option<String> {
    (words.split_whitespace().count() <= MOST_WORDS).then(|| words.to_owned())
}

/// Decided: a name that fits two people is a question, also when the answer calls it new, so that no person is chosen or
/// made twice by a guess. The price is one tap for a business with two people of the same name.
fn who<Id: Copy + PartialEq>(person: &Person, names: &Names<Id>, found: &Found<Id>) -> Result<Who<Id>, Question> {
    let (ids, new) = match person {
        Person::Known(words) => (found.person(words).to_vec(), None),
        Person::New(words) => (names.person(words), short(words)),
    };
    match (ids.as_slice(), new) {
        ([id], _) => Ok(Who::Known(*id)),
        ([], Some(name)) => Ok(Who::New(name)),
        ([], None) | ([_, _, ..], _) => Err(Question::Who),
    }
}

impl Open {
    fn of(number: &Number, why: Question) -> Self {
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
            number: number.shown().to_owned(),
            why,
            amounts: amounts.into_iter().map(money_as_typed).collect(),
            times,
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
