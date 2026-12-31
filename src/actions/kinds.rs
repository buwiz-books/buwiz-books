//! The kinds of blanks. Each kind has one check. It looks only at the form of what was filled in: whether a shop, a
//! person or a place exists is looked up later, by the action.

use std::collections::BTreeMap;

use laravel::numeric::Decimal;
use laravel::str::Uuid;
use laravel::time::civil::Date;
use serde::Serialize;
use serde_json::{Map, Value};
use unicode_normalization::UnicodeNormalization;

use crate::accounting::MONEY_SCALE;
use crate::accounting::money::NUMERIC_20_8_EXCLUSIVE_MAGNITUDE;

#[derive(Debug, Clone, Copy)]
pub enum Kind {
    Money,
    /// A whole number, zero or more.
    Number,
    Day,
    Words {
        longest: usize,
    },
    Shop,
    Person,
    /// A place of money, such as the drawer.
    Place,
    Choice(&'static [&'static str]),
    YesNo,
}

/// What a blank holds once its form is right. It is written the same way however it was typed, so the hash of a
/// receipt is made from it.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(untagged)]
pub enum Filled {
    Money(Decimal),
    Number(i64),
    Day(Date),
    Words(String),
    Id(Uuid),
    YesNo(bool),
}

impl Kind {
    /// What was filled in, or nothing for an empty blank. An error says what the blank needs.
    ///
    /// Decided: a blank is text, and only yes or no is a JSON boolean. A number in JSON can lose digits on its way, and
    /// one form is easier to check than two. The price is that a program has to send "90" and not 90.
    pub fn check(self, raw: &Value) -> Result<Option<Filled>, String> {
        if let Self::YesNo = self {
            return match raw {
                Value::Null => Ok(None),
                Value::Bool(yes) => Ok(Some(Filled::YesNo(*yes))),
                _ => Err("Answer yes or no.".into()),
            };
        }
        let text = match raw {
            Value::Null => return Ok(None),
            Value::String(text) => text.trim(),
            _ => return Err("Send this as text.".into()),
        };
        let seen;
        let text = match self {
            Self::Words { .. } => {
                seen = without_unseen_signs(text);
                seen.trim()
            }
            _ => text,
        };
        if text.is_empty() {
            return Ok(None);
        }
        let filled = match self {
            Self::Money => Filled::Money(money(text).ok_or("Write an amount, such as 1,500 or 90.50.")?),
            Self::Number => Filled::Number(number(text).ok_or("Write a whole number.")?),
            Self::Day => Filled::Day(day(text).ok_or("Write a day, such as 2027-01-18.")?),
            Self::Words { longest } => Filled::Words(words(text, longest)?),
            Self::Shop => Filled::Id(id(text).ok_or("Choose a shop.")?),
            Self::Person => Filled::Id(id(text).ok_or("Choose a person.")?),
            Self::Place => Filled::Id(id(text).ok_or("Choose a place of money.")?),
            Self::Choice(choices) => Filled::Words(
                choices
                    .iter()
                    .find(|choice| **choice == text)
                    .ok_or_else(|| format!("Choose one of these: {}.", choices.join(", ")))?
                    .to_string(),
            ),
            Self::YesNo => unreachable!("answered above"),
        };
        Ok(Some(filled))
    }
}

/// Digits, or digits in groups of three with a comma. "1,50" is neither.
fn whole_digits(text: &str) -> Option<String> {
    let groups: Vec<&str> = text.split(',').collect();
    let are_digits = groups
        .iter()
        .all(|group| !group.is_empty() && group.bytes().all(|byte| byte.is_ascii_digit()));
    let (first, rest) = groups.split_first()?;
    let are_thousands =
        rest.is_empty() || (first.len() <= 3 && !first.starts_with('0') && rest.iter().all(|group| group.len() == 3));
    (are_digits && are_thousands).then(|| groups.concat())
}

/// Decided: an amount with more decimals than the ledger keeps is refused, not rounded, so the saved amount is always
/// the typed one. A minus is refused too: the action says which way the money goes.
fn money(text: &str) -> Option<Decimal> {
    let (whole, decimals) = match text.split_once('.') {
        Some((whole, decimals)) => (whole, Some(decimals)),
        None => (text, None),
    };
    let mut digits = whole_digits(whole)?;
    if let Some(decimals) = decimals {
        let fits = (1..=MONEY_SCALE as usize).contains(&decimals.len());
        if !fits || !decimals.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        digits = format!("{digits}.{decimals}");
    }
    let amount: Decimal = digits.parse().ok()?;
    (amount < Decimal::from(NUMERIC_20_8_EXCLUSIVE_MAGNITUDE)).then(|| amount.normalized())
}

fn number(text: &str) -> Option<i64> {
    whole_digits(text)?.parse().ok()
}

fn day(text: &str) -> Option<Date> {
    let is_short = text.len() == 10 && text.bytes().all(|byte| byte.is_ascii_digit() || byte == b'-');
    is_short.then(|| text.parse().ok()).flatten()
}

/// Decided: signs that nobody sees are left out of names and words, so that two names that look the same are the same.
/// An accent that was typed as a sign of its own becomes one letter with the letter before it. The price is that an emoji
/// that is joined from several is shown as its parts, and that a heart can be shown in black. The Arabic, Syriac and
/// Kaithi number signs are format characters too, but they are seen, so they stay.
pub(crate) fn without_unseen_signs(text: &str) -> String {
    let is_unseen = |sign: char| {
        matches!(
            sign,
            '\u{00AD}' | '\u{034F}' | '\u{061C}' | '\u{115F}' | '\u{1160}' | '\u{3164}' | '\u{FFA0}' | '\u{180E}'
                | '\u{FE00}'..='\u{FE0F}' | '\u{E0100}'..='\u{E01EF}'
                | '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}'
                | '\u{2060}'..='\u{2064}' | '\u{2066}'..='\u{206F}' | '\u{FEFF}' | '\u{FFF9}'..='\u{FFFB}'
                | '\u{13430}'..='\u{1343F}' | '\u{1BCA0}'..='\u{1BCA3}' | '\u{1D173}'..='\u{1D17A}'
                | '\u{E0001}' | '\u{E0020}'..='\u{E007F}'
        )
    };
    text.chars().filter(|sign| !is_unseen(*sign)).nfc().collect()
}

fn words(text: &str, longest: usize) -> Result<String, String> {
    let words = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if words.chars().any(char::is_control) {
        return Err("Write this with letters and numbers.".into());
    }
    if words.chars().count() > longest {
        return Err(format!("Write at most {longest} letters."));
    }
    Ok(words)
}

fn id(text: &str) -> Option<Uuid> {
    text.parse().ok()
}

/// One blank of an action.
#[derive(Debug)]
pub struct Blank {
    pub name: &'static str,
    pub kind: Kind,
    /// Whether the action can not go on without it.
    pub is_needed: bool,
}

/// A blank that is empty or has the wrong form, and what it needs.
#[derive(Debug, PartialEq, Serialize)]
pub struct NeedsBlank {
    pub name: &'static str,
    pub why: String,
}

impl NeedsBlank {
    pub fn new(name: &'static str, why: impl Into<String>) -> Self {
        Self { name, why: why.into() }
    }
}

/// The blanks of one call, each with the right form. An empty one is not in it.
#[derive(Debug, Serialize)]
#[serde(transparent)]
pub struct Blanks(BTreeMap<&'static str, Filled>);

impl Blanks {
    /// Checks every blank, and names all that are missing or wrong at once.
    pub fn fill(blanks: &'static [Blank], raw: &Map<String, Value>) -> Result<Self, Vec<NeedsBlank>> {
        let mut filled = BTreeMap::new();
        let mut needs = Vec::new();
        for blank in blanks {
            match blank.kind.check(raw.get(blank.name).unwrap_or(&Value::Null)) {
                Ok(Some(value)) => {
                    filled.insert(blank.name, value);
                }
                Ok(None) if blank.is_needed => needs.push(NeedsBlank::new(blank.name, "Fill this in.")),
                Ok(None) => {}
                Err(why) => needs.push(NeedsBlank::new(blank.name, why)),
            }
        }
        if needs.is_empty() { Ok(Self(filled)) } else { Err(needs) }
    }

    pub fn money(&self, name: &str) -> Option<Decimal> {
        match self.0.get(name)? {
            Filled::Money(amount) => Some(amount.clone()),
            _ => None,
        }
    }

    pub fn number(&self, name: &str) -> Option<i64> {
        match self.0.get(name)? {
            Filled::Number(number) => Some(*number),
            _ => None,
        }
    }

    pub fn day(&self, name: &str) -> Option<Date> {
        match self.0.get(name)? {
            Filled::Day(day) => Some(*day),
            _ => None,
        }
    }

    pub fn words(&self, name: &str) -> Option<String> {
        match self.0.get(name)? {
            Filled::Words(words) => Some(words.clone()),
            _ => None,
        }
    }

    pub fn id(&self, name: &str) -> Option<Uuid> {
        match self.0.get(name)? {
            Filled::Id(id) => Some(*id),
            _ => None,
        }
    }

    pub fn yes(&self, name: &str) -> Option<bool> {
        match self.0.get(name)? {
            Filled::YesNo(yes) => Some(*yes),
            _ => None,
        }
    }
}
