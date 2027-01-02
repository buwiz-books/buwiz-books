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
    /// An account of the books.
    Account,
    /// Something the app made itself, such as a receipt or a question, by its ID.
    Record,
    Choice(&'static [&'static str]),
    YesNo,
    /// A person by ID, or by the name when the person may be new.
    Who,
    /// Lines with blanks of their own.
    Lines(&'static [Blank]),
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
    Lines(Vec<Blanks>),
}

/// A person as they were named in a blank.
#[derive(Debug, Clone, PartialEq)]
pub enum Who {
    Known(Uuid),
    Named(String),
}

const LONGEST_NAME: usize = 120;
const MOST_LINES: usize = 200;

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
        if let Self::Lines(blanks) = self {
            return lines(blanks, raw).map_err(|needs| needs.why);
        }
        let text = match raw {
            Value::Null => return Ok(None),
            Value::String(text) => text.trim(),
            _ => return Err("Send this as text.".into()),
        };
        let seen;
        let text = match self {
            Self::Words { .. } | Self::Who => {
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
            Self::Account => Filled::Id(id(text).ok_or("Choose an account.")?),
            Self::Record => Filled::Id(id(text).ok_or("Choose a receipt or a question.")?),
            Self::Choice(choices) => Filled::Words(
                choices
                    .iter()
                    .find(|choice| **choice == text)
                    .ok_or_else(|| format!("Choose one of these: {}.", choices.join(", ")))?
                    .to_string(),
            ),
            Self::Who => match id(text) {
                Some(id) => Filled::Id(id),
                None => Filled::Words(words(text, LONGEST_NAME)?),
            },
            Self::YesNo | Self::Lines(_) => unreachable!("answered above"),
        };
        Ok(Some(filled))
    }
}

/// Decided: a line with all its blanks empty is no line, because a page shows an empty line to type in. The price is that
/// nobody is told about it.
fn lines(blanks: &'static [Blank], raw: &Value) -> Result<Option<Filled>, NeedsLines> {
    let raw = match raw {
        Value::Null => return Ok(None),
        Value::Array(lines) if lines.len() > MOST_LINES => {
            return Err(NeedsLines::as_a_list(format!("Write at most {MOST_LINES} lines.")));
        }
        Value::Array(lines) => lines,
        _ => return Err(NeedsLines::as_a_list("Send this as a list.")),
    };
    let mut filled = Vec::new();
    let mut wrong = Vec::new();
    let mut needs_lines = Vec::new();
    for (position, line) in (1..).zip(raw) {
        let Value::Object(line) = line else {
            return Err(NeedsLines::as_a_list("Send each line with its blanks."));
        };
        if let Some(unknown) = line.keys().find(|name| blanks.iter().all(|blank| blank.name != *name)) {
            wrong.push(format!("Line {position} has no blank '{unknown}'."));
            continue;
        }
        let is_empty = |value: &Value| value.is_null() || value.as_str().is_some_and(|text| text.trim().is_empty());
        if line.values().all(is_empty) {
            continue;
        }
        match Blanks::fill(blanks, line) {
            Ok(line) => filled.push(line),
            Err(needs) => needs_lines.extend(needs.into_iter().map(|need| {
                wrong.push(format!("Line {position}, {}: {}", need.name, need.why));
                NeedsLine {
                    line: position,
                    blank: need.name,
                    why: need.why,
                }
            })),
        }
    }
    if !wrong.is_empty() {
        let has_each = needs_lines.len() == wrong.len();
        return Err(NeedsLines {
            why: wrong.join(" "),
            lines: if has_each { needs_lines } else { Vec::new() },
        });
    }
    Ok((!filled.is_empty()).then_some(Filled::Lines(filled)))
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
pub(crate) fn money(text: &str) -> Option<Decimal> {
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
fn without_unseen_signs(text: &str) -> String {
    text.chars().filter(|sign| !is_unseen(*sign)).nfc().collect()
}

/// Whether nobody sees this sign.
pub(crate) fn is_unseen(sign: char) -> bool {
    matches!(
        sign,
        '\u{00AD}' | '\u{034F}' | '\u{061C}' | '\u{115F}' | '\u{1160}' | '\u{3164}' | '\u{FFA0}' | '\u{180E}'
            | '\u{FE00}'..='\u{FE0F}' | '\u{E0100}'..='\u{E01EF}'
            | '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{2064}' | '\u{2066}'..='\u{206F}' | '\u{FEFF}' | '\u{FFF9}'..='\u{FFFB}'
            | '\u{13430}'..='\u{1343F}' | '\u{1BCA0}'..='\u{1BCA3}' | '\u{1D173}'..='\u{1D17A}'
            | '\u{E0001}' | '\u{E0020}'..='\u{E007F}'
    )
}

/// The key that every comparison of two names in the door uses on both sides.
///
/// Decided: two names that look the same are the same name. The key of a name: unseen signs left out, NFC, runs of
/// whitespace (the no-break spaces too) to one space, trimmed, lower case, the apostrophes and quotes U+2018 U+2019
/// U+201A U+201B U+2032 to ' and U+201C U+201D U+201E U+2033 to ", the dashes U+2010 to U+2015 and U+2212 to -. Nothing
/// else is folded: letters of another script that look alike, full-width forms and ligatures stay different.
///
/// The import keeps the name rule it has on main, because its replay key is built from the records it finds. A wider
/// rule there would change the key of rows already imported. The price is that an import can miss a name that the door
/// would find. It then says so, as on main.
pub(crate) fn name_key(name: &str) -> String {
    let seen = without_unseen_signs(name);
    let words: Vec<&str> = seen.split_whitespace().collect();
    words
        .join(" ")
        .replace(['\u{2018}', '\u{2019}', '\u{201A}', '\u{201B}', '\u{2032}'], "'")
        .replace(['\u{201C}', '\u{201D}', '\u{201E}', '\u{2033}'], "\"")
        .replace(|sign| matches!(sign, '\u{2010}'..='\u{2015}' | '\u{2212}'), "-")
        .to_lowercase()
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
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct NeedsBlank {
    pub name: &'static str,
    pub why: String,
    /// What `why` says about the lines of a list, with the place of each. Empty when it is about the list as a whole.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub lines: Vec<NeedsLine>,
}

/// What one blank of a line needs.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct NeedsLine {
    /// The position among the lines that were sent, from 1 on, as the sentence says it.
    pub line: usize,
    pub blank: &'static str,
    pub why: String,
}

/// What a list needs. `lines` is everything that `why` says, or empty.
struct NeedsLines {
    why: String,
    lines: Vec<NeedsLine>,
}

impl NeedsLines {
    fn as_a_list(why: impl Into<String>) -> Self {
        Self {
            why: why.into(),
            lines: Vec::new(),
        }
    }
}

impl NeedsBlank {
    pub fn new(name: &'static str, why: impl Into<String>) -> Self {
        Self {
            name,
            why: why.into(),
            lines: Vec::new(),
        }
    }
}

/// The blanks of one call, each with the right form. An empty one is not in it.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(transparent)]
pub struct Blanks(BTreeMap<&'static str, Filled>);

impl Blanks {
    /// Checks every blank, and names all that are missing or wrong at once.
    pub fn fill(blanks: &'static [Blank], raw: &Map<String, Value>) -> Result<Self, Vec<NeedsBlank>> {
        let mut filled = BTreeMap::new();
        let mut needs = Vec::new();
        for blank in blanks {
            let raw = raw.get(blank.name).unwrap_or(&Value::Null);
            let checked = match blank.kind {
                Kind::Lines(blanks) => lines(blanks, raw),
                kind => kind.check(raw).map_err(NeedsLines::as_a_list),
            };
            match checked {
                Ok(Some(value)) => {
                    filled.insert(blank.name, value);
                }
                Ok(None) if blank.is_needed => needs.push(NeedsBlank::new(blank.name, "Fill this in.")),
                Ok(None) => {}
                Err(NeedsLines { why, lines }) => needs.push(NeedsBlank {
                    name: blank.name,
                    why,
                    lines,
                }),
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

    pub fn who(&self, name: &str) -> Option<Who> {
        match self.0.get(name)? {
            Filled::Id(id) => Some(Who::Known(*id)),
            Filled::Words(name) => Some(Who::Named(name.clone())),
            _ => None,
        }
    }

    pub fn lines(&self, name: &str) -> &[Self] {
        match self.0.get(name) {
            Some(Filled::Lines(lines)) => lines,
            _ => &[],
        }
    }

    pub fn yes(&self, name: &str) -> Option<bool> {
        match self.0.get(name)? {
            Filled::YesNo(yes) => Some(*yes),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::name_key;

    #[test]
    fn the_key_of_a_name() {
        for (name, key) in [
            ("  Jen Santos\t", "jen santos"),
            ("JOS\u{C9}", "jos\u{E9}"),
            ("Jose\u{301}", "jos\u{E9}"),
            ("G\u{200B}Cash\u{FEFF}", "gcash"),
            ("Box  at \u{A0} Home", "box at home"),
            ("Box\u{A0}at\u{202F}Home", "box at home"),
            ("a\u{2018}b\u{2019}c\u{201A}d\u{201B}e\u{2032}f", "a'b'c'd'e'f"),
            ("a\u{201C}b\u{201D}c\u{201E}d\u{2033}e", "a\"b\"c\"d\"e"),
            (
                "a\u{2010}b\u{2011}c\u{2012}d\u{2013}e\u{2014}f\u{2015}g\u{2212}h",
                "a-b-c-d-e-f-g-h",
            ),
        ] {
            assert_eq!(name_key(name), key, "{name:?}");
        }
        // A Cyrillic letter, a full-width letter and a ligature stay what they are.
        for (name, other) in [("\u{430}na", "ana"), ("\u{FF41}na", "ana"), ("\u{FB01}sh", "fish")] {
            assert_eq!(name_key(name), name);
            assert_ne!(name_key(name), name_key(other), "{name:?}");
        }
    }
}
