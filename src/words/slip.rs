//! The answer about a sentence, and its check. The answer only points: at a number, at a place for it, at words of the
//! sentence and at lines of short lists. What the check lets through has only amounts that our code read.
//!
//! Decided: the check guarantees the numbers: each once, none made up, none lost. It checks the direction of pay-and-owe
//! sentences by the listed forms. It does not compare the person or the place of the answer with the words; the card shows
//! both beside every number, and nothing is saved without the press.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::forms::{Hint, Known, person_in_list, words_of_a_name};
use super::numbers::{Amount, Ask, Cut, Name, Number, NumberName, PieceKind, Reading, Word, WordName};
use super::said::{Said, said};
use crate::actions::day_sum::DRAWER;

pub type AccountName = Name<'a'>;
pub type PersonName = Name<'p'>;
pub type PlaceName = Name<'m'>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SlipAction {
    #[serde(rename = "day.close")]
    DayClose,
    #[serde(rename = "cost.save")]
    CostSave,
    #[serde(rename = "none")]
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GoesTo {
    DrawerNow,
    PaidOut,
    WalletIn,
    NotPaid,
    OldDebtsPaid,
    ITook,
    MoneyInNoSale,
    StaysForTomorrow,
    SaidTotal,
    CostTotal,
    NotMoney,
    TakenBack,
    NotSure,
}

/// The whole answer. It has no field for an amount, a sum or free text, and a field that is not here refuses it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Answer {
    pub action: SlipAction,
    pub lines: Vec<Line>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Line {
    pub number: NumberName,
    pub goes_to: GoesTo,
    /// The words that say what was paid.
    #[serde(default)]
    pub what: Vec<WordName>,
    #[serde(default)]
    pub account: Option<AccountName>,
    #[serde(default)]
    pub person: Option<PersonName>,
    /// The name of a person who is not in the list.
    #[serde(default)]
    pub person_words: Vec<WordName>,
    #[serde(default)]
    pub place: Option<PlaceName>,
}

/// The short lists that the answer can point at: a1 is the first account, p1 the first person and m1 the first place.
/// The drawer of the shop is called `DRAWER`, as in the sum.
#[derive(Debug, Clone, Default)]
pub struct Lists {
    pub accounts: Vec<String>,
    pub people: Vec<String>,
    pub places: Vec<String>,
}

/// Why nothing of an answer is used.
#[derive(Debug, Clone, PartialEq)]
pub enum Refused {
    /// It does not have the strict shape.
    Shape,
    /// A number that is not in the sentence.
    Number(NumberName),
    /// A word that is not in the sentence.
    Word(WordName),
    /// A line that is not in a short list.
    NotInList(String),
}

/// Much longer than an answer about the longest sentence.
const LONGEST_ANSWER: usize = 100_000;

/// As long as the same words in the blanks of an action.
const LONGEST_WORDS: usize = 120;

impl Answer {
    pub fn read(raw: &str) -> Result<Self, Refused> {
        if raw.len() > LONGEST_ANSWER {
            return Err(Refused::Shape);
        }
        serde_json::from_str(raw).map_err(|_| Refused::Shape)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Person {
    Known(String),
    New(String),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Blank {
    DrawerNow,
    /// Without a place it was paid from the drawer.
    PaidOut {
        what: String,
        account: Option<String>,
        person: Option<Person>,
        from: Option<String>,
    },
    WalletIn {
        place: String,
    },
    NotPaid {
        person: Person,
    },
    /// Without a place it was paid into the drawer.
    OldDebtPaid {
        person: Person,
        place: Option<String>,
    },
    ITook,
    StaysForTomorrow,
    SaidTotal,
    CostTotal {
        what: String,
        account: Option<String>,
        person: Option<Person>,
        from: String,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Filled {
    pub number: NumberName,
    pub amount: Amount,
    pub blank: Blank,
}

/// Why a number waits for an answer of the person.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Question {
    /// "I heard 90. Where does it go?"
    LeftOut,
    NotSure,
    UsedTwice,
    TwoForOneBlank,
    /// Our code can not read it alone. Its reading has what can be offered.
    WhichAmount,
    /// The answer calls it money, and our code does not. Or it can be a part of a date and an amount.
    IsItMoney,
    /// Our code calls it money, and the answer does not.
    IsItNotMoney,
    /// The sentence corrects it and the answer does not, or the other way round.
    WasItCorrected,
    /// The sentence says that the money went the other way.
    WhichWay,
    /// The number stands after an order to the app, such as "save".
    AnOrder,
    /// The blank is not one of this action.
    OtherAction,
    What,
    Who,
    WhichPlace,
    /// The answer has no field for why money came in that is no sale.
    WhyItCameIn,
    /// One person is in "not paid" and in "paid an old debt", which Close the day refuses.
    InBothLists,
    /// A line needs an amount above zero.
    Zero,
}

/// What the answer says about a number that waits. The card shows it for the person to pick, and never saves it alone.
#[derive(Debug, Clone, PartialEq)]
pub struct Told {
    pub goes_to: GoesTo,
    pub what: String,
    pub people: Vec<Person>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Open {
    pub number: NumberName,
    pub why: Question,
    /// Only when the answer has exactly one line for the number.
    pub told: Option<Told>,
}

/// Every number of the sentence, each in exactly one of the lists.
#[derive(Debug, Clone, PartialEq)]
pub struct Checked {
    pub action: SlipAction,
    pub filled: Vec<Filled>,
    pub open: Vec<Open>,
    pub not_money: Vec<NumberName>,
    pub taken_back: Vec<NumberName>,
    /// Words for one that are most likely no number. They are shown and do not stop Save.
    pub weak: Vec<NumberName>,
}

impl Checked {
    pub fn may_be_saved(&self) -> bool {
        self.open.is_empty() && !self.filled.is_empty()
    }
}

enum Found {
    Filled(Blank, Amount),
    Open(Question),
    NotMoney,
    TakenBack,
    Weak,
}

/// Checks an answer against the sentence, by the table "What the check does" in docs/plans/blueprint/steps/step-1.md.
pub fn check(cut: &Cut, lists: &Lists, answer: &Answer) -> Result<Checked, Refused> {
    let words: Vec<&str> = cut.words().map(Word::shown).collect();
    let count = cut.numbers().count();
    let mut lines: BTreeMap<NumberName, Vec<Pointed>> = BTreeMap::new();
    for line in &answer.lines {
        if line.number.position() >= count {
            return Err(Refused::Number(line.number));
        }
        let pointed = Pointed::of(line, &words, lists)?;
        lines.entry(line.number).or_default().push(pointed);
    }
    let mut found = Vec::new();
    for (piece, said) in cut.pieces.iter().zip(said(cut, lists)) {
        if let PieceKind::Number(number) = &piece.kind {
            let lines = lines.get(&number.name).map_or(&[][..], Vec::as_slice);
            found.push((number.name, find(&said, number, answer.action, lines)));
        }
    }
    ask_about_two_for_one_blank(&mut found, &lines);
    ask_about_both_lists(&mut found, &Known::of(lists).people);
    let mut checked = Checked::of(answer.action, found);
    for open in &mut checked.open {
        if let Some([line]) = lines.get(&open.number).map(Vec::as_slice) {
            open.told = Some(Told {
                goes_to: line.goes_to,
                what: line.what.clone(),
                people: line.people.clone(),
            });
        }
    }
    Ok(checked)
}

impl Checked {
    fn of(action: SlipAction, found: Vec<(NumberName, Found)>) -> Self {
        let mut checked = Self {
            action,
            filled: Vec::new(),
            open: Vec::new(),
            not_money: Vec::new(),
            taken_back: Vec::new(),
            weak: Vec::new(),
        };
        for (number, found) in found {
            match found {
                Found::Filled(blank, amount) => checked.filled.push(Filled { number, amount, blank }),
                Found::Open(why) => checked.open.push(Open {
                    number,
                    why,
                    told: None,
                }),
                Found::NotMoney => checked.not_money.push(number),
                Found::TakenBack => checked.taken_back.push(number),
                Found::Weak => checked.weak.push(number),
            }
        }
        checked
    }
}

struct Pointed {
    goes_to: GoesTo,
    what: String,
    account: Option<String>,
    people: Vec<Person>,
    place: Option<String>,
}

impl Pointed {
    fn of(line: &Line, words: &[&str], lists: &Lists) -> Result<Self, Refused> {
        let text_of = |names: &[WordName]| -> Result<String, Refused> {
            let words: Result<Vec<&str>, Refused> = names
                .iter()
                .map(|name| words.get(name.position()).copied().ok_or(Refused::Word(*name)))
                .collect();
            Ok(words?.join(" "))
        };
        let new_person = Some(text_of(&line.person_words)?).filter(|name| !name.is_empty());
        let known_person = in_list(&lists.people, line.person)?;
        Ok(Self {
            goes_to: line.goes_to,
            what: text_of(&line.what)?,
            account: in_list(&lists.accounts, line.account)?,
            people: known_person
                .map(Person::Known)
                .into_iter()
                .chain(new_person.map(Person::New))
                .collect(),
            place: in_list(&lists.places, line.place)?,
        })
    }

    fn what(&self) -> Result<String, Question> {
        if self.what.is_empty() || self.what.chars().count() > LONGEST_WORDS {
            return Err(Question::What);
        }
        Ok(self.what.clone())
    }

    fn person_if_any(&self) -> Result<Option<Person>, Question> {
        match self.people.as_slice() {
            [] => Ok(None),
            [Person::New(name)] if name.chars().count() > LONGEST_WORDS => Err(Question::Who),
            [person] => Ok(Some(person.clone())),
            _ => Err(Question::Who),
        }
    }

    fn person(&self) -> Result<Person, Question> {
        self.person_if_any()?.ok_or(Question::Who)
    }

    fn in_the_drawer(&self, blank: Blank) -> Result<Blank, Question> {
        match self.place.as_deref() {
            None | Some(DRAWER) => Ok(blank),
            Some(_) => Err(Question::WhichPlace),
        }
    }

    fn without_a_place(&self, blank: Blank) -> Result<Blank, Question> {
        if self.place.is_some() {
            return Err(Question::WhichPlace);
        }
        Ok(blank)
    }

    fn blank(&self, action: SlipAction) -> Result<Blank, Question> {
        match (action, self.goes_to) {
            (SlipAction::DayClose, GoesTo::DrawerNow) => self.in_the_drawer(Blank::DrawerNow),
            (SlipAction::DayClose, GoesTo::PaidOut) => Ok(Blank::PaidOut {
                what: self.what()?,
                account: self.account.clone(),
                person: self.person_if_any()?,
                from: self.place.clone(),
            }),
            (SlipAction::DayClose, GoesTo::WalletIn) => match self.place.as_deref() {
                None | Some(DRAWER) => Err(Question::WhichPlace),
                Some(place) => Ok(Blank::WalletIn { place: place.into() }),
            },
            (SlipAction::DayClose, GoesTo::NotPaid) => self.without_a_place(Blank::NotPaid { person: self.person()? }),
            (SlipAction::DayClose, GoesTo::OldDebtsPaid) => Ok(Blank::OldDebtPaid {
                person: self.person()?,
                place: self.place.clone(),
            }),
            (SlipAction::DayClose, GoesTo::ITook) => self.in_the_drawer(Blank::ITook),
            (SlipAction::DayClose, GoesTo::MoneyInNoSale) => Err(Question::WhyItCameIn),
            (SlipAction::DayClose, GoesTo::StaysForTomorrow) => self.in_the_drawer(Blank::StaysForTomorrow),
            (SlipAction::DayClose, GoesTo::SaidTotal) => self.without_a_place(Blank::SaidTotal),
            (SlipAction::CostSave, GoesTo::CostTotal) => Ok(Blank::CostTotal {
                what: self.what()?,
                account: self.account.clone(),
                person: self.person_if_any()?,
                from: self.place.clone().ok_or(Question::WhichPlace)?,
            }),
            (SlipAction::DayClose, GoesTo::CostTotal)
            | (
                SlipAction::CostSave,
                GoesTo::DrawerNow
                | GoesTo::PaidOut
                | GoesTo::WalletIn
                | GoesTo::NotPaid
                | GoesTo::OldDebtsPaid
                | GoesTo::ITook
                | GoesTo::MoneyInNoSale
                | GoesTo::StaysForTomorrow
                | GoesTo::SaidTotal,
            )
            | (
                SlipAction::None,
                GoesTo::DrawerNow
                | GoesTo::PaidOut
                | GoesTo::WalletIn
                | GoesTo::NotPaid
                | GoesTo::OldDebtsPaid
                | GoesTo::ITook
                | GoesTo::MoneyInNoSale
                | GoesTo::StaysForTomorrow
                | GoesTo::SaidTotal
                | GoesTo::CostTotal,
            ) => Err(Question::OtherAction),
            (SlipAction::DayClose | SlipAction::CostSave | SlipAction::None, GoesTo::NotMoney) => {
                Err(Question::IsItNotMoney)
            }
            (SlipAction::DayClose | SlipAction::CostSave | SlipAction::None, GoesTo::TakenBack) => {
                Err(Question::WasItCorrected)
            }
            (SlipAction::DayClose | SlipAction::CostSave | SlipAction::None, GoesTo::NotSure) => Err(Question::NotSure),
        }
    }
}

fn in_list<const LETTER: char>(list: &[String], name: Option<Name<LETTER>>) -> Result<Option<String>, Refused> {
    let Some(name) = name else { return Ok(None) };
    match list.get(name.position()) {
        Some(line) => Ok(Some(line.clone())),
        None => Err(Refused::NotInList(name.to_string())),
    }
}

fn find(said: &Said, number: &Number, action: SlipAction, lines: &[Pointed]) -> Found {
    let line = match lines {
        [] => None,
        [line] => Some(line),
        _ => return Found::Open(Question::UsedTwice),
    };
    match &number.reading {
        Reading::NotMoney(_) => no_amount(line, Found::NotMoney),
        Reading::Weak(_) => no_amount(line, Found::Weak),
        Reading::Ask(Ask::IsItMoney) => Found::Open(Question::IsItMoney),
        Reading::Choose(_) | Reading::Apart { .. } | Reading::Ask(Ask::Times { .. } | Ask::Amount) => {
            let is_back = line.is_some_and(|line| line.goes_to == GoesTo::TakenBack);
            if said.is_taken_back && is_back {
                Found::TakenBack
            } else {
                Found::Open(Question::WhichAmount)
            }
        }
        Reading::One(amount) => line.map_or(Found::Open(Question::LeftOut), |line| {
            fill(said, amount, action, line).unwrap_or_else(Found::Open)
        }),
    }
}

/// A number that our code does not take for money. The answer can only agree.
fn no_amount(line: Option<&Pointed>, found: Found) -> Found {
    let Some(line) = line else { return found };
    match line.goes_to {
        GoesTo::NotMoney | GoesTo::TakenBack => found,
        GoesTo::NotSure => Found::Open(Question::NotSure),
        GoesTo::DrawerNow
        | GoesTo::PaidOut
        | GoesTo::WalletIn
        | GoesTo::NotPaid
        | GoesTo::OldDebtsPaid
        | GoesTo::ITook
        | GoesTo::MoneyInNoSale
        | GoesTo::StaysForTomorrow
        | GoesTo::SaidTotal
        | GoesTo::CostTotal => Found::Open(Question::IsItMoney),
    }
}

fn fill(said: &Said, amount: &Amount, action: SlipAction, line: &Pointed) -> Result<Found, Question> {
    match (said.is_taken_back, line.goes_to == GoesTo::TakenBack) {
        (true, true) => return Ok(Found::TakenBack),
        (false, false) => {}
        (true, false) | (false, true) => return Err(Question::WasItCorrected),
    }
    let blank = line.blank(action)?;
    if let Some(why) = said.asks {
        return Err(why);
    }
    if said.way.is_some_and(|hint| disagrees(hint, line.goes_to)) {
        return Err(Question::WhichWay);
    }
    if amount.value().is_zero() && needs_more_than_zero(&blank) {
        return Err(Question::Zero);
    }
    Ok(Found::Filled(blank, amount.clone()))
}

fn needs_more_than_zero(blank: &Blank) -> bool {
    match blank {
        Blank::PaidOut { .. } | Blank::NotPaid { .. } | Blank::OldDebtPaid { .. } | Blank::CostTotal { .. } => true,
        Blank::DrawerNow | Blank::WalletIn { .. } | Blank::ITook | Blank::StaysForTomorrow | Blank::SaidTotal => false,
    }
}

/// Two numbers for a blank that holds one: both are asked. A number that is open for another reason counts too.
fn ask_about_two_for_one_blank(found: &mut [(NumberName, Found)], lines: &BTreeMap<NumberName, Vec<Pointed>>) {
    let blank_of = |number: &NumberName| match lines.get(number).map(Vec::as_slice) {
        Some([line]) if holds_one_number(line.goes_to) => {
            let place = line.place.as_deref().filter(|_| line.goes_to == GoesTo::WalletIn);
            Some((line.goes_to, place))
        }
        _ => None,
    };
    let mut numbers: BTreeMap<_, usize> = BTreeMap::new();
    for (number, _) in found.iter() {
        if let Some(blank) = blank_of(number) {
            *numbers.entry(blank).or_default() += 1;
        }
    }
    for (number, found) in found {
        let has_another = blank_of(number).is_some_and(|blank| numbers.get(&blank).is_some_and(|count| *count > 1));
        if has_another && matches!(found, Found::Filled(..)) {
            *found = Found::Open(Question::TwoForOneBlank);
        }
    }
}

fn holds_one_number(goes_to: GoesTo) -> bool {
    match goes_to {
        GoesTo::DrawerNow
        | GoesTo::WalletIn
        | GoesTo::ITook
        | GoesTo::StaysForTomorrow
        | GoesTo::SaidTotal
        | GoesTo::CostTotal => true,
        GoesTo::PaidOut
        | GoesTo::NotPaid
        | GoesTo::OldDebtsPaid
        | GoesTo::MoneyInNoSale
        | GoesTo::NotMoney
        | GoesTo::TakenBack
        | GoesTo::NotSure => false,
    }
}

fn ask_about_both_lists(found: &mut [(NumberName, Found)], people: &[Vec<String>]) {
    let key = |person: &Person| {
        let (Person::Known(name) | Person::New(name)) = person;
        let words = words_of_a_name(name);
        let said: Vec<&str> = words.iter().map(String::as_str).collect();
        person_in_list(&said, people).cloned().unwrap_or(words)
    };
    let (mut not_paid, mut paid) = (BTreeSet::new(), BTreeSet::new());
    for (_, found) in found.iter() {
        match found {
            Found::Filled(Blank::NotPaid { person }, _) => not_paid.insert(key(person)),
            Found::Filled(Blank::OldDebtPaid { person, .. }, _) => paid.insert(key(person)),
            Found::Filled(..) | Found::Open(_) | Found::NotMoney | Found::TakenBack | Found::Weak => false,
        };
    }
    for (_, found) in found {
        if let Found::Filled(Blank::NotPaid { person } | Blank::OldDebtPaid { person, .. }, _) = found {
            let key = key(person);
            if not_paid.contains(&key) && paid.contains(&key) {
                *found = Found::Open(Question::InBothLists);
            }
        }
    }
}

/// Whether the blank can not be right when the sentence says this way. What is counted or said about the whole day is
/// neither paid nor owed.
fn disagrees(hint: Hint, goes_to: GoesTo) -> bool {
    match goes_to {
        GoesTo::PaidOut | GoesTo::CostTotal | GoesTo::ITook => hint != Hint::WentOut,
        GoesTo::NotPaid => hint != Hint::StillOwed,
        GoesTo::WalletIn | GoesTo::OldDebtsPaid | GoesTo::MoneyInNoSale => hint != Hint::CameToUs,
        GoesTo::DrawerNow
        | GoesTo::StaysForTomorrow
        | GoesTo::SaidTotal
        | GoesTo::NotMoney
        | GoesTo::TakenBack
        | GoesTo::NotSure => true,
    }
}
