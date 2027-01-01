//! Cuts a text into numbers with names (n1, n2) and words (w1, w2), and reads each number by the table "How a number is
//! read" in docs/plans/blueprint/steps/step-1.md. Where two readings are possible it asks and never picks one.

use std::fmt;
use std::ops::Range;
use std::str::FromStr;

use laravel::numeric::Decimal;
use serde::{Deserialize, Serialize};

use super::{
    NumberWord, Part, changes_the_number, is_counted, is_each, is_measure, is_money_word, is_month,
    is_month_or_another_word, is_part_of_the_day, is_percent_word, links_a_count, number_words,
};
use crate::actions::kinds::{is_unseen, money, name_key};

/// An amount that our code read in a text.
///
/// Decided: it has no public constructor and can not be deserialized, so no answer of an AI can become one. The price is
/// that a test can only get one from a text.
#[derive(Debug, Clone, PartialEq)]
pub struct Amount(Decimal);

/// Longer than any amount that the ledger holds.
const LONGEST_AMOUNT: usize = 32;

impl Amount {
    pub fn value(&self) -> &Decimal {
        &self.0
    }

    fn of(text: &str) -> Option<Self> {
        (text.len() <= LONGEST_AMOUNT).then(|| money(text).map(Self)).flatten()
    }

    fn times(&self, count: i64) -> Option<Self> {
        Self::of(&(&self.0 * Decimal::from(count)).normalized().to_string())
    }
}

/// The name of a piece or of a line of a list, such as n2. In an answer it is the only way to point at something.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Name<const LETTER: char>(usize);

pub type NumberName = Name<'n'>;
pub type WordName = Name<'w'>;

impl<const LETTER: char> Name<LETTER> {
    /// The position in its list, from 0.
    pub(super) fn position(self) -> usize {
        self.0 - 1
    }
}

impl<const LETTER: char> fmt::Display for Name<LETTER> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{LETTER}{}", self.0)
    }
}

impl<const LETTER: char> FromStr for Name<LETTER> {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let digits = text.strip_prefix(LETTER).unwrap_or_default();
        let is_short = (1..=6).contains(&digits.len()) && !digits.starts_with('0');
        if is_short && digits.bytes().all(|byte| byte.is_ascii_digit()) {
            digits.parse().map(Self).map_err(|_| "not a name".into())
        } else {
            Err("not a name".into())
        }
    }
}

impl<const LETTER: char> TryFrom<String> for Name<LETTER> {
    type Error = String;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        text.parse()
    }
}

impl<const LETTER: char> From<Name<LETTER>> for String {
    fn from(name: Name<LETTER>) -> Self {
        name.to_string()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Reading {
    /// One amount, and no other reading.
    One(Amount),
    /// Two amounts that it can mean. The person picks.
    Choose([Amount; 2]),
    Ask(Ask),
    NotMoney(NotMoney),
    /// The word for one. It is mostly an article, as in "one more".
    Weak(Amount),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Ask {
    /// "3 times 400 is 1,200?"
    Times { count: i64, each: Amount, total: Amount },
    /// Our code has no amount to offer. The person types it.
    Amount,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotMoney {
    Time,
    Date,
    Percent,
    Count,
}

const UNCLEAR: Reading = Reading::Ask(Ask::Amount);

impl Reading {
    fn one(amount: Option<Amount>) -> Self {
        amount.map_or(UNCLEAR, Self::One)
    }

    fn choose(first: &str, second: &str) -> Self {
        match (Amount::of(first), Amount::of(second)) {
            (Some(first), Some(second)) => Self::Choose([first, second]),
            _ => UNCLEAR,
        }
    }

    fn times(count: i64, each: &Amount) -> Self {
        each.times(count).map_or(UNCLEAR, |total| {
            Self::Ask(Ask::Times {
                count,
                each: each.clone(),
                total,
            })
        })
    }

    /// An amount for each of several.
    fn for_each(self, count: Option<i64>) -> Self {
        match (self, count) {
            (Self::One(each) | Self::Weak(each), Some(count)) => Self::times(count, &each),
            (Self::Weak(one), None) => Self::Weak(one),
            (Self::NotMoney(why), _) => Self::NotMoney(why),
            (Self::One(_), None) | (Self::Choose(_) | Self::Ask(_), _) => UNCLEAR,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Number {
    pub name: NumberName,
    pub text: String,
    pub reading: Reading,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Word {
    pub name: WordName,
    pub text: String,
    /// The word as it is compared.
    pub(super) key: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum PieceKind {
    Number(Number),
    Word(Word),
    /// A sign that is no part of a number or a word, or the end of a line.
    Mark(char),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Piece {
    /// The bytes of the text that this piece stands for.
    pub at: Range<usize>,
    pub kind: PieceKind,
}

/// A text in pieces, in the order of the text. What is in no piece is a space or a sign that nobody sees.
#[derive(Debug, Clone, PartialEq)]
pub struct Cut {
    pub pieces: Vec<Piece>,
}

impl Cut {
    pub fn numbers(&self) -> impl Iterator<Item = &Number> {
        self.pieces.iter().filter_map(|piece| match &piece.kind {
            PieceKind::Number(number) => Some(number),
            PieceKind::Word(_) | PieceKind::Mark(_) => None,
        })
    }

    pub fn words(&self) -> impl Iterator<Item = &Word> {
        self.pieces.iter().filter_map(|piece| match &piece.kind {
            PieceKind::Word(word) => Some(word),
            PieceKind::Number(_) | PieceKind::Mark(_) => None,
        })
    }
}

/// Cuts a text of any length. The work grows with the length and not faster.
pub fn cut(text: &str) -> Cut {
    let tokens = tokens(text);
    let is_turned = text
        .chars()
        .any(|sign| matches!(sign, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}'));
    let mut pieces = Vec::new();
    let (mut numbers, mut words, mut start) = (0, 0, 0);
    let mut count = None;
    while let Some(token) = tokens.get(start) {
        let end = end_of_number(&tokens, start);
        let (at, kind) = if end > start {
            let at = token.at.start..tokens[end - 1].at.end;
            let run = Run {
                text,
                tokens: &tokens,
                start,
                end,
            };
            let reading = if is_turned { UNCLEAR } else { run.read(count) };
            count = run.count_of(&reading);
            numbers += 1;
            let number = Number {
                name: Name(numbers),
                text: text[at.clone()].to_string(),
                reading,
            };
            (at, PieceKind::Number(number))
        } else if let Sort::Mark(mark) = token.sort {
            if matches!(mark, '.' | ';' | '!' | '?' | '\n') {
                count = None;
            }
            (token.at.clone(), PieceKind::Mark(mark))
        } else {
            words += 1;
            let word = Word {
                name: Name(words),
                text: text[token.at.clone()].to_string(),
                key: token.key.clone(),
            };
            (token.at.clone(), PieceKind::Word(word))
        };
        pieces.push(Piece { at, kind });
        start = end.max(start + 1);
    }
    Cut { pieces }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Sort {
    /// It has a digit of any script in it.
    Digits,
    Word,
    Mark(char),
}

#[derive(Debug)]
struct Token {
    at: Range<usize>,
    /// How the token is compared: in lower case, and with the plain form of each sign.
    key: String,
    sort: Sort,
    /// A sign that touches the number can change it, such as a minus.
    has_a_sign_before: bool,
}

/// The plain form of a full-width sign, a dash, an apostrophe and the sign for "times".
fn plain(sign: char) -> char {
    match sign {
        '\u{FF01}'..='\u{FF5E}' => char::from_u32(sign as u32 - 0xFEE0).unwrap_or(sign),
        '\u{2010}'..='\u{2013}' | '\u{2212}' => '-',
        '\u{2018}' | '\u{2019}' => '\'',
        '\u{D7}' => 'x',
        _ => sign,
    }
}

fn is_letter_or_digit(sign: char) -> bool {
    sign.is_alphanumeric() || unicode_normalization::char::is_combining_mark(sign)
}

fn tokens(text: &str) -> Vec<Token> {
    let signs: Vec<(usize, char)> = text.char_indices().map(|(at, sign)| (at, plain(sign))).collect();
    let end_at = |position: usize| signs.get(position).map_or(text.len(), |(at, _)| *at);
    let mut tokens = Vec::new();
    let mut start = 0;
    while let Some(&(at, sign)) = signs.get(start) {
        let is_line_end = matches!(sign, '\n' | '\r' | '\t');
        if (sign.is_whitespace() && !is_line_end) || is_unseen(sign) {
            start += 1;
            continue;
        }
        let end = if is_letter_or_digit(sign) {
            end_of_token(&signs, start)
        } else {
            start + 1
        };
        let typed: String = signs[start..end].iter().map(|(_, sign)| sign).collect();
        let (key, sort) = if !is_letter_or_digit(sign) {
            (String::new(), Sort::Mark(if is_line_end { '\n' } else { sign }))
        } else if typed.contains(char::is_numeric) {
            (typed.to_lowercase(), Sort::Digits)
        } else {
            (name_key(&typed), Sort::Word)
        };
        tokens.push(Token {
            at: at..end_at(end),
            key,
            sort,
            has_a_sign_before: has_a_sign_before(&signs[..start]),
        });
        start = end;
    }
    tokens
}

/// Where the token that begins at `start` ends. A sign stays in it when it stands between two digits, and a dash or an
/// apostrophe also between two letters.
fn end_of_token(signs: &[(usize, char)], start: usize) -> usize {
    let seen_from = |from: usize| (from..signs.len()).find(|position| !is_unseen(signs[*position].1));
    let mut end = start + 1;
    loop {
        let Some(next) = seen_from(end) else { return end };
        if is_letter_or_digit(signs[next].1) {
            end = next + 1;
            continue;
        }
        let Some(after) = seen_from(next + 1) else { return end };
        if !joins(
            signs[start..end].iter().map(|(_, sign)| *sign),
            signs[next].1,
            signs[after].1,
        ) {
            return end;
        }
        end = after + 1;
    }
}

fn joins(token: impl DoubleEndedIterator<Item = char> + Clone, sign: char, after: char) -> bool {
    let before = token.clone().next_back().unwrap_or(' ');
    if before.is_numeric() && after.is_numeric() {
        return !sign.is_whitespace();
    }
    let are_letters = before.is_alphabetic() && after.is_alphabetic();
    let begins_a_number = || {
        let head: String = token.clone().take(5).collect::<String>().to_lowercase();
        before.is_alphabetic() && after.is_numeric() && matches!(head.as_str(), "tig" | "alas" | "ika")
    };
    match sign {
        '\'' => are_letters,
        '-' => are_letters || begins_a_number(),
        _ => false,
    }
}

/// Whether the signs before a number can make another number of it: "-500", ".50", "3 ,270". A sign for the money is
/// left out.
fn has_a_sign_before(before: &[(usize, char)]) -> bool {
    let mut signs = before.iter().rev().map(|(_, sign)| *sign).peekable();
    signs.next_if_eq(&'₱');
    let (sign, before_it) = (signs.next(), signs.next());
    match sign {
        Some('-' | '+') => true,
        Some('.') => before_it != Some('.'),
        Some(',') => !before_it.is_some_and(char::is_alphabetic),
        _ => false,
    }
}

fn parts_of(token: &Token) -> Option<Vec<NumberWord>> {
    match token.sort {
        Sort::Word => number_words(&token.key),
        Sort::Digits | Sort::Mark(_) => None,
    }
}

/// The parts of a word for an amount for each one, such as "tiglimandaan".
fn parts_for_each(token: &Token) -> Option<Vec<NumberWord>> {
    match token.sort {
        Sort::Word => number_words(token.key.strip_prefix("tig")?.trim_start_matches('-')),
        Sort::Digits | Sort::Mark(_) => None,
    }
}

fn is_number(token: &Token) -> bool {
    token.sort == Sort::Digits || parts_of(token).is_some() || parts_for_each(token).is_some()
}

fn is_scale(token: &Token) -> bool {
    parts_of(token)
        .is_some_and(|parts| matches!(parts[0].part, Part::Hundred | Part::Thousand | Part::Mil | Part::Loose))
}

fn is_times(token: &Token) -> bool {
    match token.sort {
        Sort::Word => matches!(token.key.as_str(), "x" | "times"),
        Sort::Mark(sign) => matches!(sign, '*' | '@'),
        Sort::Digits => false,
    }
}

/// Where the number that begins at `start` ends, or `start` when none begins there.
///
/// Decided: numbers with only a space between them are one number, which is asked, because "7 80" can be 780 or two
/// numbers. The price is a question for a list without commas.
fn end_of_number(tokens: &[Token], start: usize) -> usize {
    let begins = match &tokens[start] {
        // "Daan" alone is a road.
        token if matches!(token.key.as_str(), "daan" | "raan" | "daang" | "raang") => false,
        token if matches!(token.key.as_str(), "a" | "an") => tokens.get(start + 1).is_some_and(is_scale),
        token => is_number(token),
    };
    if !begins {
        return start;
    }
    let mut end = start + 1;
    while let Some(next) = tokens.get(end) {
        let before = &tokens[end - 1];
        let after = tokens.get(end + 1);
        let has_its_own_sign = next.sort == Sort::Digits && next.key.starts_with(['p', '₱']);
        if is_number(next) && !has_its_own_sign {
            end += 1;
            continue;
        }
        let goes_on = match (next.key.as_str(), after) {
            (_, None) => false,
            (_, Some(after)) if is_times(next) => before.sort == Sort::Digits && after.sort == Sort::Digits,
            ("at" | "and" | "y", Some(after)) => before.sort == Sort::Word && is_number(after),
            ("na", Some(after)) => before.sort == Sort::Word && is_scale(after),
            (_, Some(_)) => false,
        };
        if !goes_on {
            break;
        }
        end += 2;
    }
    end
}

/// The tokens of one number, with the text around it.
struct Run<'a> {
    text: &'a str,
    tokens: &'a [Token],
    start: usize,
    end: usize,
}

impl Run<'_> {
    fn own(&self) -> &[Token] {
        &self.tokens[self.start..self.end]
    }

    /// The word at this distance before the number, or nothing when a sign is between them.
    fn before(&self, distance: usize) -> &str {
        let from = self.start.checked_sub(distance);
        from.map_or("", |from| words_only(&self.tokens[from..self.start], 0))
    }

    /// The word at this distance after the number, or nothing when a sign is between them.
    fn after(&self, distance: usize) -> &str {
        let to = self.end + distance;
        let after = self.tokens.get(self.end..to).unwrap_or_default();
        words_only(after, distance.saturating_sub(1))
    }

    fn token_after(&self, distance: usize) -> Option<&Token> {
        self.tokens.get(self.end + distance - 1)
    }

    fn read(&self, count: Option<i64>) -> Reading {
        let (reading, is_for_each) = self.form();
        if matches!(reading, Reading::NotMoney(_)) {
            return reading;
        }
        if self.can_be_another_number() {
            return UNCLEAR;
        }
        if is_for_each || self.says_each() {
            return reading.for_each(count);
        }
        if is_money_word(self.after(1)) {
            return match reading {
                Reading::Weak(amount) => Reading::One(amount),
                Reading::One(_) | Reading::Choose(_) | Reading::Ask(_) | Reading::NotMoney(_) => reading,
            };
        }
        if self.is_percent() {
            return Reading::NotMoney(NotMoney::Percent);
        }
        if self.is_time() {
            return Reading::NotMoney(NotMoney::Time);
        }
        self.as_a_count().or_else(|| self.as_a_date()).unwrap_or(reading)
    }

    /// What the number is by its own form, and whether it says by itself that it is for each one.
    fn form(&self) -> (Reading, bool) {
        match self.own() {
            [only] if only.sort == Sort::Digits => read_digits(&only.key),
            [count, by, each] if is_times(by) => {
                let is_plain = count.sort == Sort::Digits && each.sort == Sort::Digits;
                let reading = is_plain.then(|| read_times(&count.key, &each.key));
                (reading.unwrap_or(UNCLEAR), false)
            }
            [number, scale] if number.sort == Sort::Digits && scale.sort == Sort::Word => {
                (read_scaled(number, scale), false)
            }
            [first, second] if first.sort == Sort::Digits && second.sort == Sort::Digits => {
                (self.read_thousands(first, second), false)
            }
            words => read_words(words),
        }
    }

    /// "3 270". Decided: only one digit before one group of three is read alone, because "12 500" can be 12 and 500. The
    /// price is a question for it.
    fn read_thousands(&self, first: &Token, second: &Token) -> Reading {
        let has_one_space = self.text[first.at.end..second.at.start].chars().count() == 1;
        let is_first = first.key.len() == 1 && first.key != "0" && first.key.bytes().all(|byte| byte.is_ascii_digit());
        let group = second
            .key
            .split_once('.')
            .map_or(second.key.as_str(), |(group, _)| group);
        let is_group = group.len() == 3 && group.bytes().all(|byte| byte.is_ascii_digit());
        if has_one_space && is_first && is_group {
            read_plain(&format!("{},{}", first.key, second.key))
        } else {
            UNCLEAR
        }
    }

    fn can_be_another_number(&self) -> bool {
        let is_foreign = |token: Option<&Token>| {
            token.is_some_and(|token| matches!(token.sort, Sort::Mark('$' | '€' | '£' | '¥' | '¢' | '₩')))
        };
        let before = self.start.checked_sub(1).and_then(|before| self.tokens.get(before));
        self.own()[0].has_a_sign_before
            || is_foreign(before)
            || is_foreign(self.token_after(1))
            || changes_the_number(self.after(1))
            || matches!(self.after(1), "minus" | "less")
            || matches!(self.before(1), "usd" | "minus" | "less")
    }

    fn says_each(&self) -> bool {
        [self.before(2), self.before(1), self.after(1), self.after(2)]
            .into_iter()
            .any(is_each)
    }

    fn is_percent(&self) -> bool {
        let has_the_sign = self.token_after(1).is_some_and(|token| token.sort == Sort::Mark('%'));
        self.own().len() == 1 && (has_the_sign || is_percent_word(self.after(1)))
    }

    fn is_time(&self) -> bool {
        let is_hour = self.small().is_some_and(|hour| (1..=12).contains(&hour));
        let says_so = self.before(1) == "alas"
            || matches!(self.after(1), "am" | "pm" | "o'clock")
            || (self.after(1) == "ng" && is_part_of_the_day(self.after(2)));
        is_hour && says_so
    }

    /// Decided: next to a month that is also a name or another word a number is asked, because "utang ni Jun 20" is an
    /// amount. The price is a question for a day in June.
    fn as_a_date(&self) -> Option<Reading> {
        let is_digits = self.own()[0].sort == Sort::Digits;
        if !is_digits || !self.small().is_some_and(|day| (1..=31).contains(&day)) {
            return None;
        }
        let short_month = match &self.tokens[..self.start] {
            [.., month, dot] if month.key.len() <= 4 && dot.sort == Sort::Mark('.') => month.key.as_str(),
            _ => "",
        };
        let has_its_own_number = self.token_after(2).is_some_and(is_number);
        let month_after = if has_its_own_number { "" } else { self.after(1) };
        let near = [self.before(1), short_month, month_after];
        if near.into_iter().any(is_month_or_another_word) {
            return Some(UNCLEAR);
        }
        let is_date = self.before(1) == "ika" || near.into_iter().any(is_month);
        is_date.then_some(Reading::NotMoney(NotMoney::Date))
    }

    /// A number before a word for what is counted. A person or a thing can also name the next cost, as in "GCash 50 washer
    /// 300", so there the sentence must leave no other reading.
    fn as_a_count(&self) -> Option<Reading> {
        let has_na = self.own()[0].sort == Sort::Word && self.after(1) == "na";
        let distance = if has_na { 2 } else { 1 };
        let thing = self.after(distance);
        if !is_measure(thing) && !is_counted(thing) {
            return None;
        }
        let count = Reading::NotMoney(NotMoney::Count);
        if is_measure(thing) {
            return Some(if self.is_small_amount() { count } else { UNCLEAR });
        }
        let is_bound = has_na || (self.own()[0].sort == Sort::Word && self.own()[0].key.ends_with("ng"));
        let is_count = self.small().is_some() && (is_bound || (self.begins_a_part() && !self.is_a_list(distance)));
        Some(if is_count { count } else { UNCLEAR })
    }

    fn begins_a_part(&self) -> bool {
        let before = self.start.checked_sub(1).and_then(|before| self.tokens.get(before));
        before.is_none_or(|before| matches!(before.sort, Sort::Mark(_)) || links_a_count(&before.key))
    }

    /// Whether the thing that is counted has a number of its own. An amount for each one is not such a number.
    fn is_a_list(&self, distance: usize) -> bool {
        let Some(next) = self.token_after(distance + 1).filter(|next| is_number(next)) else {
            return false;
        };
        let says_each = self.token_after(distance + 2).is_some_and(|token| is_each(&token.key));
        !next.key.starts_with("tig") && !says_each
    }

    /// A whole number below 100 in one token.
    fn small(&self) -> Option<i64> {
        let [only] = self.own() else { return None };
        match only.sort {
            Sort::Digits => bare(&only.key).filter(|number| *number < 100),
            Sort::Word => match parts_of(only)?.as_slice() {
                [word] => match word.part {
                    Part::Unit(number) | Part::Teen(number) | Part::Tens(number) => Some(number),
                    Part::Hundreds(_)
                    | Part::Hundred
                    | Part::Thousand
                    | Part::OneThousand
                    | Part::Mil
                    | Part::Loose
                    | Part::At
                    | Part::And => None,
                },
                _ => None,
            },
            Sort::Mark(_) => None,
        }
    }

    /// Whether the number can stand before a measure: "1.5 kilo", "1/2 kilo", "kalahating kilo".
    fn is_small_amount(&self) -> bool {
        let [only] = self.own() else { return false };
        let whole = only.key.split(['.', '/']).next().unwrap_or_default();
        only.sort == Sort::Word
            || (whole.len() <= 3
                && only
                    .key
                    .chars()
                    .all(|sign| sign.is_ascii_digit() || matches!(sign, '.' | '/')))
    }

    fn count_of(&self, reading: &Reading) -> Option<i64> {
        match reading {
            Reading::NotMoney(NotMoney::Count) => self.small(),
            Reading::NotMoney(NotMoney::Time | NotMoney::Date | NotMoney::Percent)
            | Reading::One(_)
            | Reading::Choose(_)
            | Reading::Ask(_)
            | Reading::Weak(_) => None,
        }
    }
}

fn words_only(tokens: &[Token], position: usize) -> &str {
    let has_a_mark = tokens.iter().any(|token| matches!(token.sort, Sort::Mark(_)));
    let token = tokens.get(position).filter(|_| !has_a_mark);
    token.map_or("", |token| token.key.as_str())
}

/// A whole number with at most four digits and without a zero in front.
fn bare(text: &str) -> Option<i64> {
    let is_bare = (1..=4).contains(&text.len()) && !text.starts_with('0') && text.bytes().all(|b| b.is_ascii_digit());
    is_bare.then(|| text.parse().ok()).flatten()
}

fn read_digits(key: &str) -> (Reading, bool) {
    let unclear = (UNCLEAR, false);
    let (Some(first), Some(last)) = (
        key.find(|sign: char| sign.is_ascii_digit()),
        key.rfind(|sign: char| sign.is_ascii_digit()),
    ) else {
        return unclear;
    };
    if !key.is_ascii() {
        return unclear;
    }
    let (head, body, tail) = (&key[..first], &key[first..=last], &key[last + 1..]);
    match head {
        "" | "p" | "php" => (read_body(body, tail), false),
        "tig" | "tig-" if tail.is_empty() => (read_plain(body), true),
        "alas" | "alas-" if tail.is_empty() && is_hour(body) => (Reading::NotMoney(NotMoney::Time), false),
        "ika" | "ika-" if tail.is_empty() && bare(body).is_some() => (Reading::NotMoney(NotMoney::Date), false),
        _ => unclear,
    }
}

fn read_body(body: &str, tail: &str) -> Reading {
    match tail {
        "" => read_signs(body),
        "k" => read_times_thousand(body),
        "am" | "pm" if is_hour(body) => Reading::NotMoney(NotMoney::Time),
        "st" | "nd" | "rd" | "th" if bare(body).is_some_and(|day| day <= 31) => Reading::NotMoney(NotMoney::Date),
        _ if is_money_word(tail) => read_signs(body),
        _ if is_measure(tail) && bare(body).is_some_and(|count| count < 1_000) => Reading::NotMoney(NotMoney::Count),
        _ => UNCLEAR,
    }
}

/// A number whose first and last signs are digits.
fn read_signs(body: &str) -> Reading {
    if body
        .bytes()
        .all(|byte| byte.is_ascii_digit() || matches!(byte, b',' | b'.'))
    {
        return read_plain(body);
    }
    if let Some((count, each)) = body.split_once(['x', '*', '@']) {
        return read_times(count, each);
    }
    if let Some((thousands, hundreds)) = body.split_once('k') {
        return match (bare(thousands), bare(hundreds)) {
            (Some(thousands @ ..1_000), Some(hundreds @ ..10)) => Reading::choose(
                &(thousands * 1_000 + hundreds * 100).to_string(),
                &(thousands * 1_000 + hundreds).to_string(),
            ),
            _ => UNCLEAR,
        };
    }
    if body.contains(':') && is_hour(body) {
        return Reading::NotMoney(NotMoney::Time);
    }
    if is_date(body) {
        return Reading::NotMoney(NotMoney::Date);
    }
    UNCLEAR
}

/// Digits, commas and one point.
fn read_plain(text: &str) -> Reading {
    let (whole, decimals) = match text.split_once('.') {
        Some((whole, decimals)) => (whole, Some(decimals)),
        None => (text, None),
    };
    if whole.len() > 1 && whole.starts_with('0') {
        return UNCLEAR;
    }
    let is_short = !whole.contains(',') && whole.len() <= 3;
    match decimals.map(str::as_bytes) {
        None => match whole.split_once(',') {
            Some((pesos, centavos)) if centavos.len() == 2 => {
                Reading::choose(&format!("{pesos}{centavos}"), &format!("{pesos}.{centavos}"))
            }
            _ => Reading::one(Amount::of(whole)),
        },
        Some([_]) if is_short => match Amount::of(text) {
            Some(amount) => match amount.times(1_000) {
                Some(thousands) => Reading::Choose([thousands, amount]),
                None => UNCLEAR,
            },
            None => UNCLEAR,
        },
        Some([_] | [_, _]) => Reading::one(Amount::of(text)),
        Some([_, _, b'0']) if is_short && whole != "0" => Reading::choose(&text.replace('.', ""), text),
        Some(_) => UNCLEAR,
    }
}

fn read_times_thousand(number: &str) -> Reading {
    let (whole, decimals) = number.split_once('.').unwrap_or((number, "0"));
    let is_plain = bare(whole).is_some_and(|whole| whole < 1_000) || whole == "0";
    if !is_plain || decimals.len() > 2 || !decimals.bytes().all(|byte| byte.is_ascii_digit()) {
        return UNCLEAR;
    }
    Reading::one(Amount::of(number).and_then(|number| number.times(1_000)))
}

fn read_times(count: &str, each: &str) -> Reading {
    let (count, each) = match bare(count) {
        Some(number) => (Some(number), each),
        None => (bare(each), count),
    };
    match (count, read_digits(each)) {
        (Some(count @ ..1_000), (Reading::One(each), false)) => Reading::times(count, &each),
        _ => UNCLEAR,
    }
}

fn is_hour(text: &str) -> bool {
    let (hour, minutes) = text.split_once(':').unwrap_or((text, "00"));
    let is_hour =
        hour == "0" || hour == "00" || bare(hour.strip_prefix('0').unwrap_or(hour)).is_some_and(|hour| hour < 24);
    is_hour && minutes.len() == 2 && minutes.parse::<u8>().is_ok_and(|minutes| minutes < 60)
}

/// "2027-01-18", "1/18/2027", "18/1/2027" and "1/18". A part such as "1/2" is no date.
fn is_date(text: &str) -> bool {
    let number = |part: &str| bare(part.strip_prefix('0').unwrap_or(part));
    let is_day = |month: Option<i64>, day: Option<i64>| {
        month.is_some_and(|month| month <= 12) && day.is_some_and(|day| day <= 31)
    };
    let either = |first: &str, second: &str| {
        let (first, second) = (number(first), number(second));
        is_day(first, second) || is_day(second, first)
    };
    let dashes: Vec<&str> = text.splitn(4, '-').collect();
    let slashes: Vec<&str> = text.splitn(4, '/').collect();
    match (dashes.as_slice(), slashes.as_slice()) {
        ([year, month, day], _) => year.len() == 4 && number(year).is_some() && is_day(number(month), number(day)),
        (_, [first, second, year]) => matches!(year.len(), 2 | 4) && number(year).is_some() && either(first, second),
        (_, [first, second]) => !matches!(text, "1/2" | "1/3" | "2/3" | "1/4" | "3/4") && either(first, second),
        _ => false,
    }
}

/// "3 libo" and "5 daan".
fn read_scaled(number: &Token, scale: &Token) -> Reading {
    let parts = parts_of(scale).unwrap_or_default();
    let [scale] = parts.as_slice() else {
        return UNCLEAR;
    };
    match scale.part {
        Part::Thousand | Part::Mil => read_times_thousand(&number.key),
        Part::Hundred => match bare(&number.key) {
            Some(hundreds @ ..10) => Reading::one(Amount::of(&(hundreds * 100).to_string())),
            _ => UNCLEAR,
        },
        Part::Unit(_)
        | Part::Teen(_)
        | Part::Tens(_)
        | Part::Hundreds(_)
        | Part::OneThousand
        | Part::Loose
        | Part::At
        | Part::And => UNCLEAR,
    }
}

fn read_words(tokens: &[Token]) -> (Reading, bool) {
    let mut words = Vec::new();
    let mut is_for_each = false;
    for (position, token) in tokens.iter().enumerate() {
        let word = |part| NumberWord {
            part,
            is_tagalog: false,
        };
        match (token.sort, token.key.as_str()) {
            (Sort::Digits | Sort::Mark(_), _) => return (UNCLEAR, false),
            (Sort::Word, "a" | "an") => words.push(word(Part::Unit(1))),
            (Sort::Word, "at" | "y") => words.push(word(Part::At)),
            (Sort::Word, "and") => words.push(word(Part::And)),
            (Sort::Word, "na") => {}
            (Sort::Word, _) => match (parts_of(token), parts_for_each(token)) {
                (Some(parts), _) => words.extend(parts),
                (None, Some(parts)) if position == 0 => {
                    is_for_each = true;
                    words.extend(parts);
                }
                (None, _) => return (UNCLEAR, false),
            },
        }
    }
    let reading = match (value_of(&words), words.as_slice()) {
        (
            Some(_),
            [
                NumberWord {
                    part: Part::Unit(1), ..
                },
            ],
        ) if tokens.len() == 1 => Amount::of("1").map_or(UNCLEAR, Reading::Weak),
        (Some(value), _) => Reading::one(Amount::of(&value.to_string())),
        (None, words) => read_spoken_short(words),
    };
    (reading, is_for_each)
}

/// "Seven eighty" and "one five": a short way to say hundreds, or something else.
fn read_spoken_short(words: &[NumberWord]) -> Reading {
    let parts: Vec<Part> = words.iter().map(|word| word.part).collect();
    let (first, rest) = match parts.as_slice() {
        [Part::Unit(first), Part::Unit(second)] => {
            return Reading::choose(
                &(first * 1_000 + second * 100).to_string(),
                &(first * 10 + second).to_string(),
            );
        }
        [Part::Unit(first), Part::Teen(rest) | Part::Tens(rest)] => (first, *rest),
        [Part::Unit(first), Part::Tens(tens), Part::Unit(unit)] => (first, tens + unit),
        _ => return UNCLEAR,
    };
    Reading::choose(&(first * 100 + rest).to_string(), &format!("{first}.{rest:02}"))
}

/// The number that these words are, when they are exactly one: thousands, hundreds, tens and units, each once and in this
/// order.
fn value_of(words: &[NumberWord]) -> Option<i64> {
    let mut reader = WordReader { words, next: 0 };
    let thousands = match reader.part()? {
        Part::OneThousand | Part::Mil => 1,
        Part::Unit(_)
        | Part::Teen(_)
        | Part::Tens(_)
        | Part::Hundreds(_)
        | Part::Hundred
        | Part::Thousand
        | Part::Loose
        | Part::At
        | Part::And => {
            let number = reader.below_a_thousand(false)?;
            let has_a_joint = words[..reader.next]
                .iter()
                .any(|word| matches!(word.part, Part::At | Part::And));
            match reader.part() {
                None => return Some(number),
                Some(Part::Thousand | Part::Mil) if !has_a_joint => number,
                Some(_) => return None,
            }
        }
    };
    reader.next += 1;
    if reader.part().is_none() {
        return Some(thousands * 1_000);
    }
    let rest = reader.below_a_thousand(true)?;
    reader.part().is_none().then_some(thousands * 1_000 + rest)
}

struct WordReader<'a> {
    words: &'a [NumberWord],
    next: usize,
}

impl WordReader<'_> {
    fn part(&self) -> Option<Part> {
        self.words.get(self.next).map(|word| word.part)
    }

    /// Takes the joint that stands here.
    fn joint(&mut self) -> Option<Part> {
        let joint = self.part().filter(|part| matches!(part, Part::At | Part::And))?;
        self.next += 1;
        Some(joint)
    }

    fn below_a_thousand(&mut self, comes_after: bool) -> Option<i64> {
        let joint = if comes_after { self.joint() } else { None };
        let Some(hundreds) = self.hundreds() else {
            return self.below_a_hundred(joint.is_some(), comes_after);
        };
        if joint == Some(Part::And) {
            return None;
        }
        if matches!(self.part(), None | Some(Part::Thousand | Part::Mil)) {
            return Some(hundreds);
        }
        let is_joined = self.joint().is_some();
        Some(hundreds + self.below_a_hundred(is_joined, true)?)
    }

    fn hundreds(&mut self) -> Option<i64> {
        let after = self.words.get(self.next + 1).map(|word| word.part);
        let (hundreds, parts) = match (self.part()?, after) {
            (Part::Hundreds(hundreds), _) => (hundreds, 1),
            (Part::Unit(unit), Some(Part::Hundred)) => (unit * 100, 2),
            _ => return None,
        };
        self.next += parts;
        Some(hundreds)
    }

    fn below_a_hundred(&mut self, is_joined: bool, comes_after: bool) -> Option<i64> {
        let word = *self.words.get(self.next)?;
        if comes_after && word.is_tagalog && !is_joined {
            return None;
        }
        self.next += 1;
        match word.part {
            Part::Unit(number) | Part::Teen(number) => Some(number),
            Part::Tens(tens) => Some(tens + self.unit_after(word.is_tagalog)),
            Part::Hundreds(_)
            | Part::Hundred
            | Part::Thousand
            | Part::OneThousand
            | Part::Mil
            | Part::Loose
            | Part::At
            | Part::And => None,
        }
    }

    /// The unit after tens, or 0. What does not belong to them stays, and then the words are not one number.
    fn unit_after(&mut self, tens_are_tagalog: bool) -> i64 {
        let is_joined = self.part() == Some(Part::At);
        let position = self.next + usize::from(is_joined);
        match self.words.get(position) {
            Some(word) if is_joined || !(tens_are_tagalog || word.is_tagalog) => match word.part {
                Part::Unit(unit) => {
                    self.next = position + 1;
                    unit
                }
                Part::Teen(_)
                | Part::Tens(_)
                | Part::Hundreds(_)
                | Part::Hundred
                | Part::Thousand
                | Part::OneThousand
                | Part::Mil
                | Part::Loose
                | Part::At
                | Part::And => 0,
            },
            Some(_) | None => 0,
        }
    }
}
