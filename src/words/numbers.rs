//! Cuts a text into numbers with names (n1, n2) and words (w1, w2), and reads each number by the table "How a number is
//! read" in docs/plans/blueprint/steps/step-1.md. The cut never loses an amount and never guesses one: when a number could
//! be money and could be something else, it asks.

use std::fmt;
use std::ops::Range;
use std::str::FromStr;

use laravel::numeric::Decimal;
use serde::{Deserialize, Serialize};

use super::signals::{
    Each, changes_the_number, each_sign, each_word, is_arrow, is_filler, is_other_money, is_other_money_code,
    is_other_money_sign, takes_a_point,
};
use super::{
    NumberWord, Part, can_name_a_cost, has_a_second_meaning, is_a_small_unit, is_counted, is_like_a_number, is_measure,
    is_money_word, is_month, is_month_or_another_word, is_part_of_the_day, is_percent_word, links_a_count,
    number_words, unit,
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
    let mut runs = read_runs(text, &tokens);
    ask_about_signals(text, &tokens, &mut runs);
    if is_turned {
        runs.iter_mut().for_each(|run| run.reading = UNCLEAR);
    }
    Cut {
        pieces: pieces(text, &tokens, runs),
    }
}

/// A number with the tokens that it stands for.
struct ReadRun {
    start: usize,
    end: usize,
    reading: Reading,
    /// It says by itself that it is an amount for each, such as "tig-400".
    is_for_each: bool,
    /// What it counts, when it can be a count.
    quantity: Option<Quantity>,
}

struct Quantity {
    /// Nothing for a count with decimals.
    count: Option<i64>,
    unit: String,
}

impl ReadRun {
    fn is_money(&self) -> bool {
        match self.reading {
            Reading::One(_) | Reading::Choose(_) | Reading::Ask(_) => true,
            Reading::NotMoney(_) | Reading::Weak(_) => false,
        }
    }
}

fn read_runs(text: &str, tokens: &[Token]) -> Vec<ReadRun> {
    let has_amounts_first = has_amounts_first(text, tokens);
    let mut runs = Vec::new();
    let mut start = 0;
    while start < tokens.len() {
        let end = end_of_number(tokens, start);
        if end > start {
            let run = Run {
                text,
                tokens,
                start,
                end,
                has_amounts_first,
            };
            let (reading, is_for_each) = run.read();
            runs.push(ReadRun {
                start,
                end,
                is_for_each,
                quantity: run.quantity(&reading),
                reading,
            });
        }
        start = end.max(start + 1);
    }
    runs
}

fn pieces(text: &str, tokens: &[Token], runs: Vec<ReadRun>) -> Vec<Piece> {
    let mut runs = runs.into_iter().peekable();
    let mut pieces = Vec::new();
    let (mut numbers, mut words, mut start) = (0, 0, 0);
    while let Some(token) = tokens.get(start) {
        let (at, kind, end) = if let Some(run) = runs.next_if(|run| run.start == start) {
            let at = token.at.start..tokens[run.end - 1].at.end;
            numbers += 1;
            let number = Number {
                name: Name(numbers),
                text: text[at.clone()].to_string(),
                reading: run.reading,
            };
            (at, PieceKind::Number(number), run.end)
        } else if let Sort::Mark(mark) = token.sort {
            (token.at.clone(), PieceKind::Mark(mark), start + 1)
        } else {
            words += 1;
            let word = Word {
                name: Name(words),
                text: text[token.at.clone()].to_string(),
                key: token.key.clone(),
            };
            (token.at.clone(), PieceKind::Word(word), start + 1)
        };
        pieces.push(Piece { at, kind });
        start = end;
    }
    pieces
}

/// How a number is told to be an amount for each of several.
struct ForEach {
    /// In a form of the table, so that a count before it can multiply it.
    is_in_form: bool,
    /// What the price is for, when the words say it.
    unit: Option<String>,
}

impl ForEach {
    /// Two signals at one number, as in "@ 250/kilo".
    fn and(self, other: Option<Self>) -> Self {
        let Some(other) = other else { return self };
        let is_same = self.unit.is_none() || other.unit.is_none() || self.unit == other.unit;
        Self {
            is_in_form: self.is_in_form && other.is_in_form && is_same,
            unit: self.unit.or(other.unit),
        }
    }

    fn fits(&self, quantity: &Quantity) -> bool {
        let is_same = self.unit.as_ref().is_none_or(|unit| *unit == quantity.unit);
        self.is_in_form && is_same && !is_a_small_unit(&quantity.unit)
    }
}

/// Asks about every amount that has a signal in its part: an amount for each, another money or another scale. A signal
/// right beside one amount belongs to that one, and any other signal to the amounts on both sides.
fn ask_about_signals(text: &str, tokens: &[Token], runs: &mut [ReadRun]) {
    let mut is_changed = vec![false; runs.len()];
    let mut for_each: Vec<Option<ForEach>> = Vec::new();
    for run in runs.iter() {
        for_each.push(run.is_for_each.then_some(ForEach {
            is_in_form: true,
            unit: None,
        }));
    }
    for (position, sides) in amounts_beside(tokens, runs).into_iter().enumerate() {
        let near = Near {
            tokens,
            runs,
            position,
            sides,
        };
        if let Some(each) = tokens[position].each() {
            for (run, found) in near.for_each(each) {
                for_each[run] = Some(found.and(for_each[run].take()));
            }
        }
        if changes_numbers(text, tokens, position, &near) {
            near.owners().into_iter().for_each(|run| is_changed[run] = true);
        }
    }
    let mut counted: Option<usize> = None;
    for (position, for_each) in for_each.into_iter().enumerate() {
        let before = position.checked_sub(1).map_or(0, |before| runs[before].end);
        if (before..runs[position].start).any(|token| ends_a_sentence(tokens, token)) {
            counted = None;
        }
        if runs[position].is_money() {
            if is_changed[position] {
                runs[position].reading = UNCLEAR;
                runs[position].quantity = None;
            } else if let Some(for_each) = for_each {
                let fits = |run: &usize| {
                    runs[*run]
                        .quantity
                        .as_ref()
                        .is_some_and(|quantity| for_each.fits(quantity))
                };
                let counting = counted.filter(fits);
                let count = counting.and_then(|run| runs[run].quantity.as_ref()?.count);
                if let Some(run) = counting {
                    runs[run].reading = Reading::NotMoney(NotMoney::Count);
                }
                let reading = std::mem::replace(&mut runs[position].reading, UNCLEAR);
                runs[position].reading = reading.for_each(count);
            }
        }
        if !matches!(runs[position].reading, Reading::Weak(_)) {
            counted = runs[position].quantity.is_some().then_some(position);
        }
    }
}

/// For each token outside the amounts, the amounts before and after it in its part of the sentence.
fn amounts_beside(tokens: &[Token], runs: &[ReadRun]) -> Vec<[Option<usize>; 2]> {
    let mut beside = vec![[None, None]; tokens.len()];
    let mut run_at = vec![None; tokens.len()];
    for (position, run) in runs.iter().enumerate() {
        run_at[run.start..run.end].fill(Some(position));
    }
    let mut look = |side: usize, positions: &mut dyn Iterator<Item = usize>| {
        let mut amount = None;
        for position in positions {
            match run_at[position] {
                Some(run) if runs[run].is_money() => amount = Some(run),
                None if ends_a_part_at(tokens, position) => amount = None,
                // Also in "tig-isa", which is no amount itself.
                Some(_) | None => beside[position][side] = amount,
            }
        }
    };
    look(0, &mut (0..tokens.len()));
    look(1, &mut (0..tokens.len()).rev());
    beside
}

/// A token that is in no amount, with the amounts on both sides of it.
struct Near<'a> {
    tokens: &'a [Token],
    runs: &'a [ReadRun],
    position: usize,
    sides: [Option<usize>; 2],
}

impl Near<'_> {
    /// The tokens up to the amount before, without those that have no meaning of their own.
    fn up_to_before(&self, run: usize) -> impl Iterator<Item = &Token> {
        let between = &self.tokens[self.runs[run].end..self.position];
        between.iter().rev().filter(|token| !token.is_passed_over())
    }

    fn up_to_after(&self, run: usize) -> impl Iterator<Item = &Token> {
        let between = &self.tokens[self.position + 1..self.runs[run].start];
        between.iter().filter(|token| !token.is_passed_over())
    }

    fn is_right_after(&self) -> bool {
        self.sides[0].is_some_and(|run| self.up_to_before(run).next().is_none())
    }

    fn is_right_before(&self) -> bool {
        self.sides[1].is_some_and(|run| self.up_to_after(run).next().is_none())
    }

    /// The amounts that the signal is about.
    fn owners(&self) -> Vec<usize> {
        let sides = match (self.is_right_after(), self.is_right_before()) {
            (true, false) => [self.sides[0], None],
            (false, true) => [None, self.sides[1]],
            (true, true) | (false, false) => self.sides,
        };
        sides.into_iter().flatten().collect()
    }

    fn for_each(&self, each: Each) -> Vec<(usize, ForEach)> {
        let in_form = |unit: Option<String>| ForEach { is_in_form: true, unit };
        let [before, after] = self.sides;
        match (each, before, after) {
            (Each::AmountAfter, _, Some(after)) if self.is_right_before() => return vec![(after, in_form(None))],
            (Each::AmountBefore, Some(before), _) if self.is_right_after() => {
                let unit = if self.tokens[self.position].key.is_empty() {
                    self.unit_after()
                } else {
                    None
                };
                return vec![(before, in_form(unit))];
            }
            (Each::AmountAfter | Each::AmountBefore | Each::EitherSide, _, _) => {}
        }
        let is_either = each == Each::EitherSide;
        let mut found = Vec::new();
        if let Some(before) = before {
            found.push((
                before,
                ForEach {
                    is_in_form: is_either && self.is_right_after(),
                    unit: self.unit_after(),
                },
            ));
        }
        if let Some(after) = after {
            found.push((
                after,
                ForEach {
                    is_in_form: is_either && self.up_to_after(after).take(2).count() <= 1,
                    unit: self.unit_after(),
                },
            ));
        }
        found
    }

    /// The thing that the price is for, and nothing for "isa" and "one".
    fn unit_after(&self) -> Option<String> {
        let mut after = self.tokens[self.position + 1..].iter();
        let thing = after.find(|token| !token.is_word(is_filler))?;
        (thing.sort == Sort::Word && !thing.is_number()).then(|| unit(&thing.key).to_string())
    }
}

/// Whether this token makes another amount of the numbers beside it.
fn changes_numbers(text: &str, tokens: &[Token], position: usize, near: &Near) -> bool {
    let token = &tokens[position];
    match token.sort {
        Sort::Mark(sign) => is_other_money_sign(sign),
        Sort::Word => {
            let is_in_a_time = matches!(&tokens[..position], [.., half, point]
                if token.key == "m" && matches!(half.key.as_str(), "a" | "p") && point.sort == Sort::Mark('.'));
            let is_code = || is_other_money_code(&text[token.at.clone()]);
            is_other_money(&token.key)
                || (changes_the_number(&token.key) && !is_in_a_time)
                || ((near.is_right_after() || near.is_right_before()) && is_code())
        }
        Sort::Digits => false,
    }
}

/// Whether a part of the sentence ends here. The word for "and" does not end it.
fn ends_a_part_at(tokens: &[Token], position: usize) -> bool {
    match tokens[position].sort {
        Sort::Mark('.') => !is_point_of_a_word(tokens, position),
        Sort::Mark(sign) => matches!(sign, ',' | ';' | '!' | '?' | '\n'),
        Sort::Digits | Sort::Word => false,
    }
}

fn ends_a_sentence(tokens: &[Token], position: usize) -> bool {
    ends_a_part_at(tokens, position) && tokens[position].sort != Sort::Mark(',')
}

/// The point in "Mr. Cruz".
fn is_point_of_a_word(tokens: &[Token], position: usize) -> bool {
    position
        .checked_sub(1)
        .is_some_and(|before| tokens[before].takes_a_point && tokens[before].at.end == tokens[position].at.start)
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
    /// A dash or a plus touches it.
    has_a_dash_before: bool,
    has_a_dash_after: bool,
    /// A point after it does not have to end the sentence.
    takes_a_point: bool,
    /// The number in this word.
    parts: Option<Vec<NumberWord>>,
    /// The number in a word for an amount for each one, such as "tiglimandaan".
    parts_for_each: Option<Vec<NumberWord>>,
    /// It looks like a number with a spelling that no list knows.
    is_like_a_number: bool,
}

impl Token {
    fn is_number(&self) -> bool {
        self.sort == Sort::Digits || self.parts.is_some() || self.parts_for_each.is_some()
    }

    fn is_word(&self, is_one: impl Fn(&str) -> bool) -> bool {
        self.sort == Sort::Word && is_one(&self.key)
    }

    /// A scale can stand after another number, but not "grand" in "grand total".
    fn is_scale(&self) -> bool {
        self.parts
            .as_ref()
            .is_some_and(|parts| matches!(parts[0].part, Part::Hundred | Part::Thousand | Part::Mil | Part::Loose))
    }

    fn is_times(&self) -> bool {
        match self.sort {
            Sort::Word => matches!(self.key.as_str(), "x" | "times"),
            Sort::Mark(sign) => matches!(sign, '*' | '@'),
            Sort::Digits => false,
        }
    }

    fn each(&self) -> Option<Each> {
        match self.sort {
            Sort::Word => each_word(&self.key),
            Sort::Mark(sign) => each_sign(sign),
            Sort::Digits => None,
        }
    }

    /// The peso sign or a word for money that is no part of the number.
    fn is_money_mark(&self) -> bool {
        self.sort == Sort::Mark('₱') || self.is_word(|word| is_money_word(word) || word == "p")
    }

    /// Nothing that stands between a signal and its number.
    fn is_passed_over(&self) -> bool {
        self.is_money_mark() || self.is_word(is_filler)
    }

    /// A count, a time or a date by its own form, such as "5kg" and "8:30".
    fn is_no_money(&self) -> bool {
        self.sort == Sort::Digits && matches!(read_digits(&self.key).0, Reading::NotMoney(_))
    }

    /// Whether the number has the name of the money in it, such as "P500" and "90php".
    fn has_a_money_word(&self) -> bool {
        let is_sign = |sign: char| !sign.is_alphabetic();
        self.sort == Sort::Digits
            && (self.key.starts_with('p') || self.key.rsplit(is_sign).next().is_some_and(is_money_word))
    }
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
        let parts_for_each = match sort {
            Sort::Word => key
                .strip_prefix("tig")
                .and_then(|number| number_words(number.trim_start_matches('-'))),
            Sort::Digits | Sort::Mark(_) => None,
        };
        let is_plain_word = sort == Sort::Word && parts_for_each.is_none();
        let typed_text = &text[at..end_at(end)];
        tokens.push(Token {
            takes_a_point: sort == Sort::Word && takes_a_point(typed_text),
            has_a_dash_before: signs[..start]
                .iter()
                .rev()
                .find(|(_, sign)| !is_unseen(*sign))
                .is_some_and(is_dash),
            has_a_dash_after: signs[end..]
                .iter()
                .find(|(_, sign)| !is_unseen(*sign))
                .is_some_and(is_dash),
            parts: is_plain_word.then(|| number_words(&key)).flatten(),
            parts_for_each,
            is_like_a_number: is_plain_word && is_like_a_number(&key),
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
        return !sign.is_whitespace() && !is_arrow(sign);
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

/// A minus, a plus, or a dash of any length.
fn is_dash((_, sign): &(usize, char)) -> bool {
    matches!(
        sign,
        '-' | '+' | '\u{2014}' | '\u{2015}' | '\u{207B}' | '\u{2796}' | '\u{FE58}' | '\u{FE63}'
    )
}

/// Whether the signs before a number can make another number of it: "-500", ".50", "3 ,270". A sign for the money is
/// left out.
fn has_a_sign_before(before: &[(usize, char)]) -> bool {
    let seen = before.iter().rev().map(|(_, sign)| *sign);
    let mut signs = seen.filter(|sign| !is_unseen(*sign)).peekable();
    signs.next_if_eq(&'₱');
    let (sign, before_it) = (signs.next(), signs.next());
    match sign {
        Some('-' | '+') => true,
        Some('.') => before_it != Some('.'),
        Some(',') => !before_it.is_some_and(char::is_alphabetic),
        _ => false,
    }
}

/// Where the number that begins at `start` ends, or `start` when none begins there.
///
/// Decided: numbers with only a space between them are one number, which is asked, because "7 80" can be 780 or two
/// numbers. The price is a question for a list without commas.
fn end_of_number(tokens: &[Token], start: usize) -> usize {
    if is_money_without_a_number(tokens, start) {
        return start + 1;
    }
    if !begins_a_number(tokens, start) {
        return start;
    }
    let mut end = start + 1;
    if is_one_of_each(tokens, start) {
        return end;
    }
    while let Some(length) = length_of_next_part(tokens, end) {
        end += length;
    }
    end
}

/// The word for one in "bawat isa 400" is no part of the amount after it.
fn is_one_of_each(tokens: &[Token], start: usize) -> bool {
    let is_each = |token: &Token| token.each() == Some(Each::EitherSide);
    let is_one = matches!(tokens[start].parts.as_deref(), Some([word]) if word.part == Part::Unit(1));
    is_one
        && start.checked_sub(1).is_some_and(|before| is_each(&tokens[before]))
        && tokens
            .get(start + 1)
            .is_some_and(|next| next.is_number() && !next.is_scale())
}

/// Whether this token can be a part of a number that has begun.
///
/// Decided: a word that only looks like a number joins number words and never digits, because "500 kwarto 300" is two
/// amounts.
fn is_part(tokens: &[Token], position: usize) -> bool {
    let token = &tokens[position];
    if token.key == "grand" {
        return is_last_word_of_its_part(tokens, position);
    }
    let comes_after_a_word = position
        .checked_sub(1)
        .is_some_and(|before| tokens[before].sort == Sort::Word);
    token.is_number() || (token.is_like_a_number && comes_after_a_word)
}

fn is_last_word_of_its_part(tokens: &[Token], position: usize) -> bool {
    let after = (position + 1..tokens.len()).find(|after| !tokens[*after].is_word(is_filler));
    after.is_none_or(|after| ends_a_part_at(tokens, after))
}

fn begins_a_number(tokens: &[Token], start: usize) -> bool {
    let token = &tokens[start];
    let next = tokens.get(start + 1);
    match token.key.as_str() {
        // "Daan" alone is a road.
        "daan" | "raan" | "daang" | "raang" => next.is_some_and(|next| next.is_word(is_money_word)),
        "grand" => false,
        "a" | "an" => next.is_some_and(Token::is_scale) && is_part(tokens, start + 1),
        _ if token.is_like_a_number => {
            let joint = usize::from(next.is_some_and(|next| matches!(next.key.as_str(), "at" | "and" | "y")));
            let number = tokens.get(start + 1 + joint);
            number.is_some_and(|number| number.sort == Sort::Word && number.is_number())
        }
        _ => token.is_number(),
    }
}

/// A word or a sign for money with no number beside it: what it names must not vanish.
fn is_money_without_a_number(tokens: &[Token], position: usize) -> bool {
    let token = &tokens[position];
    if token.sort != Sort::Mark('₱') && !token.is_word(is_money_word) {
        return false;
    }
    let has_it_after = tokens.get(position + 1).is_some_and(Token::is_number);
    let has_it_before = match &tokens[..position] {
        [.., number, na] if na.key == "na" => number.is_number(),
        [.., number] => number.is_number() || number.is_like_a_number,
        [] => false,
    };
    !has_it_after && !(has_it_before && token.sort == Sort::Word)
}

/// How many tokens from `end` on still belong to the number before them.
fn length_of_next_part(tokens: &[Token], end: usize) -> Option<usize> {
    let next = tokens.get(end)?;
    let before = &tokens[end - 1];
    if is_part(tokens, end) {
        let has_its_own_sign = next.sort == Sort::Digits && next.key.starts_with('p');
        let is_apart = has_its_own_sign || before.is_no_money() || next.is_no_money();
        return (!is_apart).then_some(1);
    }
    let after = tokens.get(end + 1)?;
    // "Ninety point five" is one number with decimals in words.
    if next.key == "point" && after.is_number() {
        return Some(2);
    }
    if next.is_times() {
        let mark = usize::from(after.is_money_mark());
        let is_digits = tokens.get(end + 1 + mark).is_some_and(|each| each.sort == Sort::Digits);
        return (before.sort == Sort::Digits && !before.is_no_money() && is_digits).then_some(2 + mark);
    }
    if before.sort != Sort::Word {
        return None;
    }
    let goes_on = match next.key.as_str() {
        "at" | "and" | "y" => is_part(tokens, end + 1),
        "na" => after.is_scale() && is_part(tokens, end + 1),
        _ => false,
    };
    if goes_on {
        return Some(2);
    }
    let has_a_joint = usize::from(after.key == "at");
    let number = tokens.get(end + 1 + has_a_joint)?;
    let is_inside = is_unfinished(before)
        && next.is_word(|word| !is_counted(word) && !has_a_second_meaning(word) && !is_money_word(word))
        && number.sort == Sort::Word
        && number.is_number();
    is_inside.then_some(1 + has_a_joint)
}

/// "Dalawang" waits for the word that it counts. An amount below ten in words is rare, so it is no name of a cost.
fn is_unfinished(token: &Token) -> bool {
    let parts = token.parts.as_deref();
    parts.is_some_and(|parts| matches!(parts, [word] if matches!(word.part, Part::Unit(2..))))
}

/// Whether the text writes an amount before its name somewhere, as in "1,500 palengke, 50 helper". Then a number before a
/// thing can be an amount too.
fn has_amounts_first(text: &str, tokens: &[Token]) -> bool {
    let mut start = 0;
    while start < tokens.len() {
        let end = end_of_number(tokens, start);
        let run = Run {
            text,
            tokens,
            start,
            end,
            has_amounts_first: false,
        };
        if end > start && run.is_an_amount_first() {
            return true;
        }
        start = end.max(start + 1);
    }
    false
}

/// A sign that ends a part of a sentence.
fn ends_a_part(sign: char) -> bool {
    matches!(sign, ',' | '.' | ';' | '!' | '?' | '(' | ')' | '\n')
}

/// The tokens of one number, with the text around it.
struct Run<'a> {
    text: &'a str,
    tokens: &'a [Token],
    start: usize,
    end: usize,
    has_amounts_first: bool,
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

    fn token_before(&self, distance: usize) -> Option<&Token> {
        self.tokens.get(self.start.checked_sub(distance)?)
    }

    /// How the number is read without the signals around it, and whether it says by itself that it is for each.
    fn read(&self) -> (Reading, bool) {
        let (reading, is_for_each) = self.form();
        let is_money = self.has_a_money_mark();
        if matches!(reading, Reading::NotMoney(_)) {
            return if is_money || self.can_be_another_number() {
                (UNCLEAR, false)
            } else {
                (reading, false)
            };
        }
        if self.can_be_another_number() {
            return (UNCLEAR, false);
        }
        if !is_money && let Some(why) = self.as_a_percent_or_a_time() {
            return (Reading::NotMoney(why), false);
        }
        if is_for_each {
            return (reading, true);
        }
        if is_money {
            let reading = match reading {
                Reading::Weak(amount) => Reading::One(amount),
                Reading::One(_) | Reading::Choose(_) | Reading::Ask(_) | Reading::NotMoney(_) => reading,
            };
            return (reading, false);
        }
        (self.as_a_count().or_else(|| self.as_a_date()).unwrap_or(reading), false)
    }

    fn is_an_amount_first(&self) -> bool {
        let is_amount = matches!(self.form(), (Reading::One(_) | Reading::Choose(_), false));
        let begins = match self.token_before(1) {
            Some(sign) if sign.sort == Sort::Mark('₱') => self.token_before(2).is_none_or(is_end_of_part),
            before => before.is_none_or(is_end_of_part),
        };
        let name = if is_money_word(self.after(1)) {
            self.after(2)
        } else {
            self.after(1)
        };
        let is_a_name = !name.is_empty() && !is_counted(name) && !has_a_second_meaning(name) && name != "na";
        let is_something_else = self.can_be_another_number()
            || each_word(name).is_some()
            || self.as_a_percent_or_a_time().is_some()
            || self.as_a_date().is_some();
        is_amount && begins && is_a_name && !is_something_else
    }

    /// Whether the peso sign or a word for money stands at the number.
    fn has_a_money_mark(&self) -> bool {
        let is_sign = |token: &Token| token.sort == Sort::Mark('₱');
        let says_money = |token: &Token| token.is_word(|word| is_money_word(word) || word == "p");
        let belongs_to_another = self.token_before(2).is_some_and(Token::is_number);
        self.own().iter().any(Token::has_a_money_word)
            || self
                .token_before(1)
                .is_some_and(|token| is_sign(token) || (says_money(token) && !belongs_to_another))
            || is_money_word(self.after(1))
            || (self.after(1) == "na" && is_money_word(self.after(2)))
    }

    /// What the number is by its own form, and whether it says by itself that it is for each one.
    fn form(&self) -> (Reading, bool) {
        match self.own() {
            [only] if only.sort == Sort::Digits => read_digits(&only.key),
            [count, by, each] if by.is_times() => {
                let is_plain = count.sort == Sort::Digits && each.sort == Sort::Digits;
                let reading = is_plain.then(|| read_times(&count.key, &each.key));
                (reading.unwrap_or(UNCLEAR), false)
            }
            [count, by, mark, each] if by.is_times() && mark.is_money_mark() => {
                (read_times(&count.key, &each.key), false)
            }
            [number, scale] if number.sort == Sort::Digits && scale.sort == Sort::Word => {
                (read_scaled(number, scale), false)
            }
            [day, year] if is_year(year) && is_month(self.before(1)) && bare(&day.key).is_some_and(|day| day <= 31) => {
                let is_date = self.after(1).is_empty();
                let reading = if is_date {
                    Reading::NotMoney(NotMoney::Date)
                } else {
                    UNCLEAR
                };
                (reading, false)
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

    /// Whether a sign or a word right beside the number, or beside its money mark, makes another amount of it.
    fn can_be_another_number(&self) -> bool {
        let changes = |token: Option<&Token>| {
            token.is_some_and(|token| {
                matches!(token.sort, Sort::Mark(sign) if sign == '#' || is_other_money_sign(sign))
                    || token.is_word(is_other_money)
            })
        };
        let before = self.tokens[..self.start].iter().rev();
        let marks = before.clone().take_while(|token| token.is_money_mark());
        // "Market-Php 500" is one word up to the number.
        let ends_with_a_mark = |token: &Token| {
            token.is_word(|word| {
                word.rsplit_once('-')
                    .is_some_and(|(_, end)| is_money_word(end) || end == "p")
            })
        };
        let has_a_dash_before = marks
            .clone()
            .any(|mark| mark.has_a_dash_before || ends_with_a_mark(mark))
            || before.clone().nth(marks.count()).is_some_and(ends_with_a_mark);
        let mark_after = self.token_after(1).filter(|token| token.is_money_mark());
        let has_a_dash_after = self.own().last().is_some_and(|token| token.has_a_dash_after)
            || mark_after.is_some_and(|mark| mark.sort == Sort::Word && mark.has_a_dash_after);
        self.own()[0].has_a_sign_before
            || self.own()[0].has_a_dash_before
            || has_a_dash_before
            || has_a_dash_after
            || changes(self.token_before(1))
            || changes(self.token_after(1))
            || (changes_the_number(self.after(1)) && self.after(1) != "grand")
            || matches!(self.before(1), "minus" | "less")
    }

    /// Whether a price for one thing follows the number: "250/kilo", "400 each".
    fn is_followed_by_each(&self) -> bool {
        let after = self.tokens[self.end..].iter().find(|token| !token.is_passed_over());
        after
            .and_then(Token::each)
            .is_some_and(|each| each != Each::AmountAfter)
    }

    fn as_a_percent_or_a_time(&self) -> Option<NotMoney> {
        let has_the_sign = self.token_after(1).is_some_and(|token| token.sort == Sort::Mark('%'));
        if self.own().len() == 1 && (has_the_sign || is_percent_word(self.after(1))) {
            return Some(NotMoney::Percent);
        }
        let is_hour = self.small().is_some_and(|hour| (1..=12).contains(&hour));
        let has_points = match self.tokens.get(self.end..self.end + 3) {
            Some([half, point, m]) => {
                matches!(half.key.as_str(), "a" | "p") && point.sort == Sort::Mark('.') && m.key == "m"
            }
            _ => false,
        };
        let says_so = has_points
            || self.before(1) == "alas"
            || matches!(self.after(1), "am" | "pm" | "o'clock")
            || (self.after(1) == "ng" && is_part_of_the_day(self.after(2)));
        (is_hour && says_so).then_some(NotMoney::Time)
    }

    /// Decided: a year with a word right after it is asked, because "January 18, 2030 kaha" can be an amount. The price is
    /// a question when the sentence goes on without a sign.
    ///
    /// Decided: next to a month that is also a name or another word a number is asked, because "utang ni Jun 20" is an
    /// amount. The price is a question for a day in June without its year.
    fn as_a_date(&self) -> Option<Reading> {
        let date = Some(Reading::NotMoney(NotMoney::Date));
        let comes_after_a_day = match &self.tokens[..self.start] {
            [.., first, second, comma] if comma.sort == Sort::Mark(',') => is_month_and_day(first, second),
            [.., first, second] => is_month_and_day(first, second),
            _ => false,
        };
        if comes_after_a_day && matches!(self.own(), [year] if is_year(year)) {
            return if self.after(1).is_empty() { date } else { Some(UNCLEAR) };
        }
        let is_digits = self.own()[0].sort == Sort::Digits;
        if !is_digits || !self.small().is_some_and(|day| (1..=31).contains(&day)) {
            return None;
        }
        let short_month = match &self.tokens[..self.start] {
            [.., month, dot] if month.key.len() <= 4 && dot.sort == Sort::Mark('.') => month.key.as_str(),
            _ => "",
        };
        let has_its_own_number = self.token_after(2).is_some_and(Token::is_number);
        let month_after = match (self.after(1), self.after(2)) {
            ("ng", month) => month,
            (month, _) if !has_its_own_number || self.has_a_year_after(2) => month,
            _ => "",
        };
        let near = [self.before(1), short_month, month_after];
        if near.into_iter().any(is_month_or_another_word) {
            let has_a_year = self.has_a_year_after(1) || (!month_after.is_empty() && self.has_a_year_after(2));
            return if has_a_year { date } else { Some(UNCLEAR) };
        }
        let is_date = self.before(1) == "ika" || near.into_iter().any(is_month);
        if is_date { date } else { None }
    }

    /// Whether a year stands at this distance, also after a comma.
    fn has_a_year_after(&self, distance: usize) -> bool {
        let has_a_comma = self
            .token_after(distance)
            .is_some_and(|token| token.sort == Sort::Mark(','));
        let distance = distance + usize::from(has_a_comma);
        let goes_on = self
            .token_after(distance + 1)
            .is_some_and(|token| token.sort == Sort::Word);
        self.token_after(distance).is_some_and(is_year) && !goes_on
    }

    /// The thing that the number counts, with its distance, and whether a linker binds the number to it.
    fn counted_thing(&self) -> Option<(&str, usize, bool)> {
        let has_na = self.after(1) == "na";
        let distance = if has_na { 2 } else { 1 };
        let thing = self.after(distance);
        let is_bound = has_na || (self.own()[0].sort == Sort::Word && self.own()[0].key.ends_with("ng"));
        (is_counted(thing) || has_a_second_meaning(thing)).then_some((thing, distance, is_bound))
    }

    /// A number before something that is counted, when it can not be an amount: a label before it, a number right after
    /// the thing, or a text that writes its amounts first make it a question.
    ///
    /// Decided: a linker, as in "tatlong washer" and "3 na washer", binds the number to the thing, so there a label
    /// before it does not matter. The price is that "tatlong washer" is never three pesos for the washer. Without one a
    /// person or an order is asked, because "50 helper" is also the pay of a helper.
    fn as_a_count(&self) -> Option<Reading> {
        let (thing, distance, is_bound) = self.counted_thing()?;
        let has_no_amount = self.begins_a_part() && !self.has_amounts_first && !self.is_a_number_after(distance);
        let is_sure = if is_bound {
            is_counted(thing) || has_no_amount
        } else {
            let is_free = is_counted(thing) && has_no_amount;
            let is_sure = self.is_a_fraction() || self.is_before_an_amount_for_each(distance) || is_free;
            is_sure && !can_name_a_cost(thing)
        };
        let is_one = self.own()[0].sort == Sort::Word && self.small() == Some(1);
        match (self.is_a_quantity() && is_sure, is_one) {
            (true, _) => Some(Reading::NotMoney(NotMoney::Count)),
            (false, true) => None,
            (false, false) => Some(UNCLEAR),
        }
    }

    /// What an amount for each after this number is multiplied by: a sure count, or one that only that amount makes sure.
    fn quantity(&self, reading: &Reading) -> Option<Quantity> {
        let is_glued = self.own().len() == 1 && self.own()[0].is_no_money();
        let (unit_key, can_count) = match (self.counted_thing(), reading) {
            (_, Reading::NotMoney(NotMoney::Count)) if is_glued => {
                let key = self.own()[0].key.as_str();
                (key.trim_start_matches(|sign: char| !sign.is_alphabetic()), true)
            }
            (Some((thing, ..)), Reading::NotMoney(NotMoney::Count)) => (thing, true),
            (Some((thing, distance, _)), Reading::Ask(Ask::Amount)) => {
                let can_count =
                    (self.begins_a_part() && !self.has_amounts_first) || self.is_before_an_amount_for_each(distance);
                let is_money = self.has_a_money_mark() || self.can_be_another_number();
                (
                    thing,
                    can_name_a_cost(thing) && self.is_a_quantity() && can_count && !is_money,
                )
            }
            _ => return None,
        };
        can_count.then(|| Quantity {
            count: self
                .small()
                .or_else(|| bare(self.own()[0].key.trim_end_matches(char::is_alphabetic))),
            unit: unit(unit_key).to_string(),
        })
    }

    fn begins_a_part(&self) -> bool {
        let links = |token: &Token| token.is_word(links_a_count);
        match (self.token_before(1), self.token_before(2)) {
            (None, _) => true,
            (Some(before), _) if is_end_of_part(before) || links(before) => true,
            // The sign at the start of a line of a list.
            (Some(before), sign) => matches!(before.sort, Sort::Mark(_)) && sign.is_none_or(is_end_of_part),
        }
    }

    fn is_a_number_after(&self, distance: usize) -> bool {
        self.token_after(distance + 1).is_some_and(Token::is_number)
    }

    /// "3 kilo @ 250", "3 kilo 250/kilo", "3 washers 400 each" and "3 washers tig-400".
    fn is_before_an_amount_for_each(&self, distance: usize) -> bool {
        let Some(next) = self.token_after(distance + 1) else {
            return false;
        };
        if next.is_times() {
            let amount = self.tokens[self.end + distance + 1..]
                .iter()
                .find(|token| !token.is_passed_over());
            return amount.is_some_and(Token::is_number);
        }
        let start = self.end + distance;
        let amount = Run {
            text: self.text,
            tokens: self.tokens,
            start,
            end: start + 1,
            has_amounts_first: false,
        };
        let says_each = next.key.starts_with("tig") || next.each().is_some();
        says_each || (next.is_number() && amount.is_followed_by_each())
    }

    /// A whole number below 100 in one token.
    fn small(&self) -> Option<i64> {
        let [only] = self.own() else { return None };
        match only.sort {
            Sort::Digits => bare(&only.key).filter(|number| *number < 100),
            Sort::Word => match only.parts.as_deref()? {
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

    /// Whether the number can count something: below 100, with at most two decimals, or a part of one.
    fn is_a_quantity(&self) -> bool {
        let [only] = self.own() else { return false };
        let is_decimal = only.key.split_once('.').is_some_and(|(whole, decimals)| {
            (whole == "0" || bare(whole).is_some_and(|whole| whole < 100))
                && decimals.len() <= 2
                && decimals.bytes().all(|byte| byte.is_ascii_digit())
        });
        self.small().is_some() || is_decimal || self.is_a_fraction()
    }

    /// "1/2" and "kalahati" are never an amount by themselves.
    fn is_a_fraction(&self) -> bool {
        matches!(self.own(), [only] if is_fraction(&only.key) || only.is_word(|word| word.starts_with("kalahati") || word == "half"))
    }
}

fn is_end_of_part(token: &Token) -> bool {
    matches!(token.sort, Sort::Mark(sign) if ends_a_part(sign))
}

fn is_month_and_day(first: &Token, second: &Token) -> bool {
    let is_month = |token: &Token| token.is_word(|word| is_month(word) || is_month_or_another_word(word));
    let is_day = |token: &Token| bare(&token.key).is_some_and(|day| day <= 31);
    (is_month(first) && is_day(second)) || (is_month(second) && (is_day(first) || first.key == "ng"))
}

fn is_year(token: &Token) -> bool {
    bare(&token.key).is_some_and(|year| (2020..2040).contains(&year))
}

fn is_fraction(text: &str) -> bool {
    matches!(text, "1/2" | "1/3" | "2/3" | "1/4" | "3/4")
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
        _ if is_measure(tail) && is_glued_count(body) => Reading::NotMoney(NotMoney::Count),
        _ => UNCLEAR,
    }
}

/// The number in "5kg", "1.5L" and "1/2kg".
fn is_glued_count(body: &str) -> bool {
    let (whole, decimals) = body.split_once('.').unwrap_or((body, "0"));
    let is_plain = whole == "0" || bare(whole).is_some_and(|whole| whole < 1_000);
    is_fraction(body) || (is_plain && decimals.len() <= 2 && decimals.bytes().all(|byte| byte.is_ascii_digit()))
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
        (_, [first, second]) => !is_fraction(text) && either(first, second),
        _ => false,
    }
}

/// "3 libo" and "5 daan".
fn read_scaled(number: &Token, scale: &Token) -> Reading {
    let Some([scale]) = scale.parts.as_deref() else {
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
            (Sort::Word, _) => match (&token.parts, &token.parts_for_each) {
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
                Some(Part::Thousand | Part::Mil) if !has_a_joint && number < 1_000 => number,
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
            // "Twelve hundred" is an English way to say 1,200.
            (Part::Teen(teen), Some(Part::Hundred)) if self.next == 0 && teen > 10 => (teen * 100, 2),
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
