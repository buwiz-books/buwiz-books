//! Cuts a text into numbers with names (n1, n2) and words (w1, w2), and reads each number by the table "How a number is
//! read" in docs/plans/blueprint/steps/step-1.md. The cut never loses an amount and never guesses one: when a number could
//! be money and could be something else, it asks.

use std::fmt;
use std::ops::Range;
use std::str::FromStr;

use laravel::numeric::Decimal;
use serde::{Deserialize, Serialize};

use super::forms::{DatePart, Item, Known, Says, is_title, matching_a_count, matching_a_date};
use super::signals::{
    Each, after_tig, changes_the_number, each_sign, each_word, is_a_signal, is_arrow, is_filler, is_harmless,
    is_other_money, is_other_money_code, is_other_money_sign, is_short_form, joins_a_scale, leaves_the_number,
};
use super::slip::Lists;
use super::{
    NumberWord, Part, can_name_a_cost, ends_with_a_scale, has_a_second_meaning, is_a_small_unit, is_any_month,
    is_container, is_counted, is_like_a_number, is_measure, is_money_word, is_money_word_after_its_number,
    is_nearly_a_scale, is_part_of_the_day, is_percent_word, links_a_count, number_words, unit,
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
    /// "3 270": one amount, or two numbers beside each other.
    Apart {
        joined: Amount,
        apart: [Amount; 2],
    },
    Ask(Ask),
    NotMoney(NotMoney),
    /// The word for one. It is mostly an article, as in "one more".
    Weak(Amount),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Ask {
    /// "3 times 400 is 1,200?"
    Times { count: i64, each: Amount, total: Amount },
    /// It looks like a day, a year or an hour, and its clause says more than that.
    IsItMoney,
    /// Our code has no amount to offer. The person types it.
    Amount,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotMoney {
    Time,
    Date,
    Percent,
    Count,
    /// The number of a table, of a paper or of a line in a list.
    Label,
}

const UNCLEAR: Reading = Reading::Ask(Ask::Amount);
const IS_IT_MONEY: Reading = Reading::Ask(Ask::IsItMoney);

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

    /// The word for one is an amount beside a word for the money.
    fn without_doubt(self) -> Self {
        match self {
            Self::Weak(amount) => Self::One(amount),
            Self::One(_) | Self::Choose(_) | Self::Apart { .. } | Self::Ask(_) | Self::NotMoney(_) => self,
        }
    }

    fn for_each(self, count: Option<i64>) -> Self {
        match (self, count) {
            (Self::One(each) | Self::Weak(each), Some(count)) => Self::times(count, &each),
            (Self::Weak(one), None) => Self::Weak(one),
            (Self::NotMoney(why), _) => Self::NotMoney(why),
            (Self::One(_), None) | (Self::Choose(_) | Self::Apart { .. } | Self::Ask(_), _) => UNCLEAR,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Number {
    pub name: NumberName,
    text: String,
    pub reading: Reading,
    /// It says by itself that it is for each one, such as "tig-isa".
    pub(super) is_for_each: bool,
}

impl Number {
    /// The number as it was typed. It is only for showing: our code compares nothing with it.
    pub fn shown(&self) -> &str {
        &self.text
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Word {
    pub name: WordName,
    text: String,
    /// The word as it is compared.
    pub(super) key: String,
    /// The plain form with its capitals.
    pub(super) typed: String,
    pub(super) is_a_name: bool,
    /// It is the money mark of a number.
    pub(super) is_a_money_mark: bool,
}

impl Word {
    /// The word as it was typed. It is only for showing: our code compares nothing with it.
    pub fn shown(&self) -> &str {
        &self.text
    }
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
    /// What ends at each piece.
    pub(super) ends: Vec<End>,
}

/// A sentence ends at a point, "!", "?" and a line end, and a clause also at a comma and a semicolon.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum End {
    No,
    Clause,
    Sentence,
}

/// A text that is longer than any sentence about a day.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TooLong;

const LONGEST_TEXT: usize = 4_000;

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

/// Cuts a text of at most 4,000 letters and signs. The work grows with the length and not faster. The names of the
/// short lists mean nothing else.
pub fn cut(text: &str, lists: &Lists) -> Result<Cut, TooLong> {
    if text.chars().nth(LONGEST_TEXT).is_some() {
        return Err(TooLong);
    }
    let mut tokens = tokens(text);
    find_the_marks(&mut tokens);
    let mut ends = ends(&tokens);
    keep_the_thousands_whole(&tokens, &mut ends);
    find_the_names(text, &mut tokens, &mut ends, &Known::of(lists));
    keep_the_dates_whole(&tokens, &mut ends);
    let is_turned = text
        .chars()
        .any(|sign| matches!(sign, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}'));
    let mut runs = read_runs(&tokens, &ends, 0..tokens.len());
    find_the_dates(&tokens, &ends, &mut runs);
    ask_about_odd_counts(&tokens, &ends, &mut runs);
    find_the_count(&tokens, &ends, &mut runs);
    ask_about_containers(&tokens, &ends, &mut runs);
    ask_about_signals(&tokens, &ends, &mut runs);
    if is_turned {
        runs.iter_mut().for_each(|run| run.reading = UNCLEAR);
    }
    Ok(pieces(text, &tokens, &ends, runs))
}

/// How many tokens without a meaning of their own can stand between two that belong together. More is no sentence, and a
/// bound keeps the work small.
const FAR: usize = 4;

fn first_with_a_meaning<'a>(mut tokens: impl Iterator<Item = &'a Token>) -> Option<&'a Token> {
    tokens.by_ref().take(FAR).find(|token| !token.is_passed_over())
}

/// A number with the tokens that it stands for.
struct ReadRun {
    start: usize,
    end: usize,
    reading: Reading,
    /// It says by itself that it is an amount for each, such as "tig-400".
    is_for_each: bool,
    has_a_money_mark: bool,
    /// What it counts, when the word after it can be counted.
    quantity: Option<Quantity>,
    /// Whether only the whole text says if it is a count. "Tatlong washer" and "5kg" say it by themselves.
    is_a_candidate: bool,
    /// Where the thing that it can count ends, when that thing is no name of a cost.
    end_of_the_thing: Option<usize>,
    has_a_measure: bool,
    has_a_container: bool,
    has_a_point: bool,
}

struct Quantity {
    /// Nothing for a count with decimals.
    count: Option<i64>,
    can_count: bool,
    unit: String,
}

impl ReadRun {
    fn count(&self) -> Option<i64> {
        self.quantity.as_ref()?.count
    }

    /// Also when it is no whole number.
    fn is_larger_than(&self, amount: &Reading) -> bool {
        let is_larger = |count| matches!(amount, Reading::One(amount) if *amount.value() < Decimal::from(count));
        self.count().is_none_or(is_larger)
    }

    fn is_money(&self) -> bool {
        match self.reading {
            Reading::One(_) | Reading::Choose(_) | Reading::Apart { .. } | Reading::Ask(_) => true,
            Reading::NotMoney(_) | Reading::Weak(_) => false,
        }
    }
}

fn read_runs(tokens: &[Token], ends: &[End], range: Range<usize>) -> Vec<ReadRun> {
    let mut runs = Vec::new();
    let mut start = range.start;
    while start < range.end {
        let end = end_of_number(tokens, ends, start);
        // In "isang libo limangraan pesos" the whole number is asked, with its last word.
        let is_asked_before = is_money_without_a_number(tokens, start)
            && is_after_nearly_a_number(tokens, start)
            && runs.last().is_some_and(|run: &ReadRun| run.end == start);
        if end > start && !is_asked_before {
            let run = Run { tokens, start, end };
            let (mut reading, is_for_each) = run.read();
            if run.is_before_a_strange_word(&reading, ends) {
                reading = UNCLEAR;
            }
            runs.push(ReadRun {
                start,
                end,
                is_for_each,
                has_a_money_mark: run.has_a_money_mark(),
                quantity: run.quantity(),
                end_of_the_thing: run.thing_after().map(|(_, distance)| end + distance),
                has_a_measure: run.thing_after().is_some_and(|(thing, _)| is_measure(thing)),
                has_a_container: run.thing_after().is_some_and(|(thing, _)| is_container(thing)),
                has_a_point: run.own().iter().any(|token| token.key.contains('.')),
                is_a_candidate: run.counted_thing().is_some()
                    && !matches!(reading, Reading::NotMoney(_) | Reading::Weak(_)),
                reading,
            });
        }
        start = end.max(start + 1);
    }
    runs
}

fn pieces(text: &str, tokens: &[Token], ends: &[End], runs: Vec<ReadRun>) -> Cut {
    let mut runs = runs.into_iter().peekable();
    let mut cut = Cut {
        pieces: Vec::new(),
        ends: Vec::new(),
    };
    let (mut numbers, mut words, mut start) = (0, 0, 0);
    while let Some(token) = tokens.get(start) {
        let (at, kind, end) = if let Some(run) = runs.next_if(|run| run.start == start) {
            let at = token.at.start..tokens[run.end - 1].at.end;
            numbers += 1;
            let number = Number {
                name: Name(numbers),
                text: text[at.clone()].to_string(),
                reading: run.reading,
                is_for_each: run.is_for_each,
            };
            (at, PieceKind::Number(number), run.end)
        } else if let Sort::Mark(mark) = token.sort {
            (token.at.clone(), PieceKind::Mark(mark), start + 1)
        } else {
            words += 1;
            let word = Word {
                name: Name(words),
                text: text[token.at.clone()].to_string(),
                key: token.said().to_string(),
                typed: token.typed.clone(),
                is_a_name: token.name.is_some(),
                is_a_money_mark: token.is_money_mark,
            };
            (token.at.clone(), PieceKind::Word(word), start + 1)
        };
        cut.pieces.push(Piece { at, kind });
        cut.ends.push(ends[end - 1]);
        start = end;
    }
    cut
}

/// The ranges of the clauses, without the sign that ends each.
fn clauses(ends: &[End]) -> Vec<Range<usize>> {
    let mut clauses = Vec::new();
    let mut start = 0;
    for end in 0..=ends.len() {
        if ends.get(end) != Some(&End::No) {
            clauses.push(start..end);
            start = end + 1;
        }
    }
    clauses
}

fn date_in(tokens: &[Token], clauses: Range<usize>, runs: &[ReadRun], is_at_the_start: bool) -> Option<Vec<usize>> {
    let found = matching_a_date(&items(tokens, clauses, runs), is_at_the_start)?;
    let is_sure = |number: &usize| runs[*number].reading == IS_IT_MONEY || runs[*number].has_a_money_mark;
    found.numbers.iter().all(is_sure).then_some(found.numbers)
}

/// The comma in "1, 500" can be the one of 1,500, so it ends no clause.
fn keep_the_thousands_whole(tokens: &[Token], ends: &mut [End]) {
    let is_it = |comma: usize| {
        let (head, group) = (&tokens[comma - 1], &tokens[comma + 1]);
        let is_head = is_all_digits(head.digits()) && head.digits().len() <= 3 && !head.key.starts_with('0');
        tokens[comma].sort == Sort::Mark(',')
            && is_head
            && is_a_group(&group.key)
            && !group.has_a_sign_before
            && !(head.key.len() < 3 && (is_a_label(tokens, comma - 1) || is_after_the_word_of_a_day(tokens, comma - 1)))
    };
    let commas = (1..tokens.len().saturating_sub(1)).filter(|comma| is_it(*comma) && !is_in_a_list(tokens, *comma));
    commas.for_each(|comma| ends[comma] = End::No);
}

/// "90, 500, 300" has three amounts, and only two of them could stay beside one comma.
fn is_in_a_list(tokens: &[Token], comma: usize) -> bool {
    let is_comma_and_number = |tokens: &mut dyn Iterator<Item = &Token>| {
        let mut without_marks = tokens.filter(|token| !token.is_money_mark);
        without_marks.next().is_some_and(|next| next.sort == Sort::Mark(','))
            && without_marks.next().is_some_and(Token::is_number)
    };
    is_comma_and_number(&mut tokens[..comma - 1].iter().rev()) || is_comma_and_number(&mut tokens[comma + 2..].iter())
}

fn is_all_digits(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit())
}

/// The last three digits of thousands, also with centavos.
fn is_a_group(key: &str) -> bool {
    let (group, centavos) = key.split_once('.').unwrap_or((key, "0"));
    group.len() == 3 && is_all_digits(group) && is_all_digits(centavos)
}

/// The point in "Feb. 18" ends no sentence, when a form of a date fills the clause around it.
fn keep_the_dates_whole(tokens: &[Token], ends: &mut [End]) {
    let mut start = 0;
    for point in 0..tokens.len() {
        if ends[point] == End::No {
            continue;
        }
        let has_a_day = tokens.get(point + 1).is_some_and(|day| day.sort == Sort::Digits);
        if has_a_day && is_point_of_a_month(tokens, point) {
            let end_from = |from: usize| (from..ends.len()).find(|at| ends[*at] != End::No).unwrap_or(ends.len());
            let end = end_from(point + 1);
            let has_another = ends.get(end) == Some(&End::Clause);
            let end = if has_another { end_from(end + 1) } else { end };
            ends[point] = End::No;
            let runs = read_runs(tokens, ends, start..end);
            if date_in(tokens, start..end, &runs, true).is_some() {
                continue;
            }
            ends[point] = End::Sentence;
        }
        start = point + 1;
    }
}

/// Makes the numbers of a date no money, when the whole clause is a form of a date. Its year can stand in the next clause.
fn find_the_dates(tokens: &[Token], ends: &[End], runs: &mut [ReadRun]) {
    let clauses = clauses(ends);
    let mut next = 0;
    for (position, clause) in clauses.iter().enumerate() {
        let first = next;
        next += runs[first..].iter().take_while(|run| run.start < clause.end).count();
        let before = clause.start.checked_sub(1);
        let is_at_the_start = before.is_none_or(|before| tokens[before].sort == Sort::Mark('\n'));
        let has_another = ends.get(clause.end) == Some(&End::Clause);
        let end = clauses.get(position + 1).filter(|_| has_another).unwrap_or(clause).end;
        let here = &mut runs[first..];
        for number in date_in(tokens, clause.start..end, here, is_at_the_start).unwrap_or_default() {
            if here[number].reading == IS_IT_MONEY {
                here[number].reading = Reading::NotMoney(NotMoney::Date);
            }
        }
    }
}

/// Asks about both numbers of "90.50 sako 3", "₱90 kilo 3" and "90 kilo 3", because each of them can be the price.
fn ask_about_odd_counts(tokens: &[Token], ends: &[End], runs: &mut [ReadRun]) {
    for position in 1..runs.len() {
        let [count, amount] = &mut runs[position - 1..=position] else {
            continue;
        };
        let is_beside = is_right_before(tokens, ends, count, amount);
        let is_odd = count.has_a_money_mark
            || count.has_a_point
            || (count.has_a_measure && count.is_larger_than(&amount.reading));
        if is_beside && is_odd && count.is_money() && amount.is_money() {
            count.reading = UNCLEAR;
            amount.reading = UNCLEAR;
        }
    }
}

/// Whether only the thing that the first number can count, and a money mark, stand between the two.
fn is_right_before(tokens: &[Token], ends: &[End], count: &ReadRun, amount: &ReadRun) -> bool {
    count.end_of_the_thing.is_some_and(|end| {
        (count.end..amount.start).all(|at| ends[at] == End::No)
            && (end..amount.start).all(|at| tokens[at].is_money_mark)
    })
}

/// Asks about both numbers of "Yelo 50 gallon 300", when no form makes the first one a count: a container can be bought
/// too, so each of them can be a price.
fn ask_about_containers(tokens: &[Token], ends: &[End], runs: &mut [ReadRun]) {
    for position in 1..runs.len() {
        let [count, amount] = &mut runs[position - 1..=position] else {
            continue;
        };
        if count.has_a_container
            && count.is_money()
            && amount.is_money()
            && is_right_before(tokens, ends, count, amount)
        {
            count.reading = UNCLEAR;
            amount.reading = UNCLEAR;
        }
    }
}

/// Makes a number a count, when its whole clause is a form of a count.
///
/// Decided: only the one count of a text is sure, and only when no clause begins with an amount, because "500 helper, 300
/// washer, 90 motor" is a list of amounts. The price is a question for who counts two things in one evening.
fn find_the_count(tokens: &[Token], ends: &[End], runs: &mut [ReadRun]) {
    let mut count = None;
    let mut next = 0;
    for clause in clauses(ends) {
        let first = next;
        next += runs[first..].iter().take_while(|run| run.start < clause.end).count();
        let here = &runs[first..next];
        if begins_with_an_amount(tokens, clause.clone(), here) {
            return;
        }
        let Some(found) = matching_a_count(&items(tokens, clause, here)) else {
            continue;
        };
        let position = found.numbers[0];
        let count_here = &here[position];
        let is_right = match found.numbers.get(1).map(|amount| &here[*amount].reading) {
            None => true,
            Some(Reading::One(_)) if found.says == Says::Count => count_here.count().is_some(),
            Some(amount @ Reading::One(_)) => !count_here.is_larger_than(amount),
            Some(_) => false,
        };
        if is_right {
            count = Some(first + position);
        }
    }
    let is_alone = runs.iter().filter(|run| run.is_a_candidate).count() == 1;
    if let Some(count) = count.filter(|_| is_alone) {
        runs[count].reading = Reading::NotMoney(NotMoney::Count);
    }
}

/// "500 yelo" and "₱500 helper". An amount alone in its clause can be the price of what is counted before it.
fn begins_with_an_amount(tokens: &[Token], clause: Range<usize>, runs: &[ReadRun]) -> bool {
    let is_sign = |token: &Token| matches!(token.sort, Sort::Mark(_)) || token.is_money_mark;
    let begin = clause.clone().find(|at| !is_sign(&tokens[*at]));
    let Some(run) = runs
        .first()
        .filter(|run| Some(run.start) == begin && run.is_money() && !run.is_for_each)
    else {
        return false;
    };
    let next = (run.end < clause.end).then(|| &tokens[run.end]);
    let has_another_word = next.is_some_and(|next| !run.is_a_candidate && next.each().is_none());
    run.has_a_money_mark || has_another_word
}

/// The clause as the forms of a count and of a date see it.
fn items<'a>(tokens: &'a [Token], clause: Range<usize>, runs: &[ReadRun]) -> Vec<Item<'a>> {
    let mut items = Vec::new();
    let mut runs = runs.iter().enumerate().peekable();
    let mut at = clause.start;
    while at < clause.end {
        let token = &tokens[at];
        let word = Item::Word {
            key: token.said(),
            typed: &token.typed,
            is_signal: token.each().is_some(),
            is_a_name: token.name.is_some(),
        };
        let Some((position, run)) = runs.next_if(|(_, run)| run.start == at) else {
            match token.sort {
                _ if token.is_money_mark => {}
                Sort::Mark(',' | ';') => items.push(Item::Comma),
                Sort::Mark('.') if token.is_in_a_name || is_point_of_a_month(tokens, at) => {}
                Sort::Mark(sign) => items.push(Item::Sign(sign)),
                Sort::Word | Sort::Digits => items.push(word),
            }
            at += 1;
            continue;
        };
        let can_count = run.is_a_candidate
            && !run.has_a_money_mark
            && run.quantity.as_ref().is_some_and(|quantity| quantity.can_count)
            && run.reading == UNCLEAR;
        items.push(match run.reading {
            _ if run.is_for_each => Item::ForEach,
            _ if can_count => Item::Count(position),
            Reading::Weak(_) => word,
            Reading::NotMoney(_) => Item::Other,
            Reading::Ask(Ask::IsItMoney) => token.date_part().map_or(Item::Other, |part| Item::Date(position, part)),
            Reading::One(_) | Reading::Choose(_) | Reading::Apart { .. } | Reading::Ask(_) => Item::Number(position),
        });
        at = run.end;
    }
    items
}

/// What the price is for, when the words say it.
struct ForEach {
    unit: Option<String>,
}

impl ForEach {
    fn fits(&self, quantity: &Quantity) -> bool {
        let is_same = self.unit.as_ref().is_none_or(|unit| *unit == quantity.unit);
        is_same && !is_a_small_unit(&quantity.unit)
    }
}

/// Asks about every amount of a clause with a signal for an amount for each, another money or another scale. A count in the
/// same clause or in the one before it multiplies an amount for each, when the signal is right beside the amount.
fn ask_about_signals(tokens: &[Token], ends: &[End], runs: &mut [ReadRun]) {
    let mut counted: Option<usize> = None;
    let mut next = 0;
    for clause in clauses(ends) {
        let end = clause.end;
        let first = next;
        next += runs[first..].iter().take_while(|run| run.start < end).count();
        let (is_changed, is_for_each) = signals_in(tokens, clause, &runs[first..next]);
        for position in first..next {
            if runs[position].is_money() && is_changed {
                runs[position].reading = UNCLEAR;
            } else if runs[position].is_money() && is_for_each {
                multiply(tokens, runs, position, counted);
            }
            if !matches!(runs[position].reading, Reading::Weak(_)) {
                let is_count = runs[position].reading == Reading::NotMoney(NotMoney::Count);
                counted = is_count.then_some(position);
            }
        }
        // A count is never for an amount two clauses away.
        if first == next || ends.get(end) == Some(&End::Sentence) {
            counted = None;
        }
    }
}

/// Whether the clause speaks of another money or scale, and whether it speaks of an amount for each.
fn signals_in(tokens: &[Token], clause: Range<usize>, runs: &[ReadRun]) -> (bool, bool) {
    let mut is_changed = false;
    let mut is_for_each = runs.iter().any(|run| run.is_for_each);
    let mut runs = runs.iter().peekable();
    for position in clause {
        while runs.next_if(|run| run.end <= position).is_some() {}
        if runs.peek().is_none_or(|run| position < run.start) {
            is_changed |= changes_numbers(tokens, position);
            is_for_each |= tokens[position].each().is_some();
        }
    }
    (is_changed, is_for_each)
}

fn multiply(tokens: &[Token], runs: &mut [ReadRun], position: usize, counted: Option<usize>) {
    let for_each = for_each(tokens, &runs[position]);
    let fits = |run: &usize| {
        let quantity = runs[*run].quantity.as_ref();
        quantity.is_some_and(|quantity| for_each.as_ref().is_some_and(|each| each.fits(quantity)))
    };
    let count = counted.filter(fits).and_then(|run| runs[run].quantity.as_ref()?.count);
    let reading = std::mem::replace(&mut runs[position].reading, UNCLEAR);
    runs[position].reading = reading.for_each(count);
}

/// What the amount is for, when a signal stands right beside it: "@ 250", "250/kilo", "bawat washer 400" or "tig-400".
fn for_each(tokens: &[Token], run: &ReadRun) -> Option<ForEach> {
    let before: Vec<&Token> = tokens[..run.start]
        .iter()
        .rev()
        .take(FAR)
        .filter(|token| !token.is_passed_over())
        .collect();
    let mut after = tokens[run.end..]
        .iter()
        .take(FAR)
        .filter(|token| !token.is_passed_over());
    let mut units = Vec::new();
    match before.as_slice() {
        [each, ..] if each.each() == Some(Each::AmountAfter) => units.push(None),
        [each, ..] if each.each() == Some(Each::EitherSide) => units.push(None),
        [thing, each, ..] if each.each() == Some(Each::EitherSide) => units.push(thing.as_unit()),
        _ => {}
    }
    match after.next() {
        // "400 each" says no unit.
        Some(each) if each.is_word(|word| each_word(word) == Some(Each::AmountBefore)) => units.push(None),
        Some(each) if each.each().is_some_and(|each| each != Each::AmountAfter) => {
            units.push(after.next().and_then(Token::as_unit));
        }
        Some(_) | None => {}
    }
    let is_said = run.is_for_each || !units.is_empty();
    let mut units = units.into_iter().flatten();
    let unit = units.next();
    let is_one = units.all(|other| Some(&other) == unit.as_ref());
    (is_said && is_one).then_some(ForEach { unit })
}

fn changes_numbers(tokens: &[Token], position: usize) -> bool {
    let token = &tokens[position];
    match token.sort {
        Sort::Mark(sign) => is_other_money_sign(sign),
        Sort::Word if token.name.is_some() => false,
        Sort::Word => {
            let is_in_a_time = token.key == "m" && is_point_in_a_time(tokens, position.saturating_sub(1));
            is_other_money_code(&token.typed)
                || is_other_money(&token.key)
                || (changes_the_number(&token.key) && !is_in_a_time)
        }
        Sort::Digits => false,
    }
}

fn ends(tokens: &[Token]) -> Vec<End> {
    let end_at = |position: usize| match tokens[position].sort {
        Sort::Mark('.') if is_point_of_a_word(tokens, position) => End::No,
        Sort::Mark('.' | '!' | '?' | '\n') => End::Sentence,
        Sort::Mark(')') if position > 0 && is_a_list_number(tokens, position - 1) => End::Sentence,
        Sort::Mark(',' | ';') => End::Clause,
        Sort::Mark(_) | Sort::Digits | Sort::Word => End::No,
    };
    (0..tokens.len()).map(end_at).collect()
}

/// The point in "Mr. Cruz" and in "p.m".
fn is_point_of_a_word(tokens: &[Token], position: usize) -> bool {
    let is_after_a_short_form = position
        .checked_sub(1)
        .is_some_and(|before| tokens[before].has_its_point);
    is_after_a_short_form || is_point_in_a_time(tokens, position)
}

fn is_point_of_a_month(tokens: &[Token], position: usize) -> bool {
    tokens[position].sort == Sort::Mark('.')
        && position
            .checked_sub(1)
            .is_some_and(|before| tokens[before].is_word(is_any_month))
}

fn is_point_in_a_time(tokens: &[Token], position: usize) -> bool {
    let half = position.checked_sub(1).map(|before| {
        tokens[before]
            .key
            .trim_start_matches(|sign: char| sign.is_ascii_digit())
    });
    tokens.get(position).is_some_and(|point| point.sort == Sort::Mark('.'))
        && matches!(half, Some("a" | "p"))
        && tokens.get(position + 1).is_some_and(|m| m.key == "m")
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
    /// How the token is compared: in lower case, and with the plain form of each sign. A name has no key, so it is in no
    /// list of words.
    key: String,
    name: Option<String>,
    /// The plain form with its capitals, for the codes of money and for names.
    typed: String,
    /// It is a number in a whole listed name, such as "GCash 2".
    is_in_a_name: bool,
    /// It is a sign or a word for the money. "P" is one only beside its number.
    is_money_mark: bool,
    sort: Sort,
    /// A sign that touches the number can change it, such as a minus.
    has_a_sign_before: bool,
    /// A dash or a plus touches it.
    has_a_dash_before: bool,
    has_a_dash_after: bool,
    /// It is a short form with a point, such as "Mr." The point does not end the sentence.
    has_its_point: bool,
    parts: Option<Vec<NumberWord>>,
    /// The number in a word for an amount for each one, such as "tiglimandaan".
    parts_for_each: Option<Vec<NumberWord>>,
    /// It looks like a number with a spelling that no list knows.
    is_like_a_number: bool,
}

impl Token {
    fn said(&self) -> &str {
        self.name.as_deref().unwrap_or(&self.key)
    }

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

    /// Nothing that stands between a signal and its number.
    fn is_passed_over(&self) -> bool {
        self.is_money_mark || self.is_word(is_filler)
    }

    /// The thing that a price is for, and nothing for "isa" and "one".
    fn as_unit(&self) -> Option<String> {
        (self.sort == Sort::Word && !self.is_number()).then(|| unit(&self.key).to_string())
    }

    /// A count, a time or a date by its own form, such as "5kg" and "8:30".
    fn is_no_money(&self) -> bool {
        let is_one = |reading| matches!(reading, Reading::NotMoney(_) | Reading::Ask(Ask::IsItMoney));
        self.sort == Sort::Digits && is_one(read_digits(&self.key).0)
    }

    /// The digits of "1" and of "P1".
    fn digits(&self) -> &str {
        let digits = self.key.strip_prefix("php").or_else(|| self.key.strip_prefix('p'));
        digits.unwrap_or(&self.key)
    }

    /// Nothing for an hour in words and for a year that is far from now: they are in no form of a date.
    fn date_part(&self) -> Option<DatePart> {
        if is_date(&self.key) {
            let signs = self.key.chars().filter(|sign| matches!(sign, '/' | '-')).count();
            Some(if signs == 2 { DatePart::Whole } else { DatePart::Short })
        } else if is_year(self) {
            Some(DatePart::Year)
        } else {
            is_day(self).then_some(DatePart::Day)
        }
    }

    /// Whether the number has the name of the money in it, such as "P500" and "90php".
    fn has_a_money_word(&self) -> bool {
        self.sort == Sort::Digits && (self.key.starts_with('p') || self.ends_with_a_money_word())
    }

    fn ends_with_a_money_word(&self) -> bool {
        let end = self.key.rsplit(|sign: char| !sign.is_alphabetic()).next();
        self.sort == Sort::Digits && end.is_some_and(|end| is_money_word(end) || end == "p")
    }
}

/// The plain form of a sign: of a full-width one, a dash, an apostrophe, the sign for "times", a line end and a space.
fn plain(sign: char) -> char {
    match sign {
        '\u{FF01}'..='\u{FF5E}' => char::from_u32(sign as u32 - 0xFEE0).unwrap_or(sign),
        '\u{2010}'..='\u{2013}' | '\u{2212}' => '-',
        '\u{2018}'..='\u{201B}' | '\u{2032}' | '\u{B4}' | '`' => '\'',
        '\u{D7}' => '*',
        '\n' | '\r' => '\n',
        _ if sign.is_whitespace() => ' ',
        _ => sign,
    }
}

/// A text in the one form that every comparison uses, with the place of each sign in the text that was typed. A sign that
/// nobody sees is not in it, and spaces beside each other are one.
struct Plain {
    signs: Vec<char>,
    places: Vec<Range<usize>>,
}

impl Plain {
    fn of(text: &str) -> Self {
        let mut plain_text = Self {
            signs: Vec::new(),
            places: Vec::new(),
        };
        for (at, typed) in text.char_indices().filter(|(_, sign)| !is_unseen(*sign)) {
            let sign = plain(typed);
            if sign != ' ' || plain_text.signs.last() != Some(&' ') {
                plain_text.signs.push(sign);
                plain_text.places.push(at..at + typed.len_utf8());
            }
        }
        plain_text
    }
}

/// The letters, the digits or the sign of a text that stand together, as a name is compared with it.
#[derive(Debug, Clone)]
pub(super) struct Spelled {
    /// The bytes of the text.
    pub at: Range<usize>,
    pub key: String,
    /// The whole token, on the first piece of it: "ma'am" and "7.50" are one.
    pub token: Option<String>,
    /// Whether the token ends with this piece.
    pub is_end: bool,
    pub is_a_sign: bool,
    pub is_a_title: bool,
}

/// A text as names are looked for in it.
///
/// Decided: names and numbers come out of one cut, because a name that a second cut does not see is lost without a
/// question. What stands beside a name can join or part its signs, so a name is compared by the pieces of its tokens, and
/// begins and ends with a token. The price is that a sign inside a listed name has to be in the sentence too. An
/// underscore is a space.
pub(super) fn spelled(text: &str) -> Vec<Spelled> {
    let Plain { signs, places } = Plain::of(text);
    let mut all: Vec<Spelled> = Vec::new();
    for token in split(&signs).into_iter().filter(|token| token.sort != Sort::Mark('_')) {
        let key = name_key(&token.typed);
        let is_a_title = is_title(&key);
        let mut whole = Some(key);
        let mut start = token.start;
        while start < token.end_of_all {
            let kind = kind_of(signs[start]);
            let same = signs[start..token.end_of_all].iter().take_while(|sign| {
                let other = kind_of(**sign);
                kind != Kind::Sign && (other == kind || unicode_normalization::char::is_combining_mark(**sign))
            });
            let end = start + same.count().max(1);
            all.push(Spelled {
                at: places[start].start..places[end - 1].end,
                key: name_key(&signs[start..end].iter().collect::<String>()),
                token: whole.take(),
                is_end: end == token.end_of_all,
                is_a_sign: kind == Kind::Sign,
                is_a_title,
            });
            start = end;
        }
    }
    all
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Letter,
    Digit,
    Sign,
}

fn kind_of(sign: char) -> Kind {
    match sign {
        _ if sign.is_numeric() => Kind::Digit,
        _ if is_letter_or_digit(sign) => Kind::Letter,
        _ => Kind::Sign,
    }
}

fn is_letter_or_digit(sign: char) -> bool {
    sign.is_alphanumeric() || unicode_normalization::char::is_combining_mark(sign)
}

/// A token before anything is known of it, by its place in the signs of the plain text.
struct Bare {
    start: usize,
    /// Before the point of a money mark.
    end: usize,
    /// With that point.
    end_of_all: usize,
    typed: String,
    key: String,
    sort: Sort,
}

/// The one place that splits a text.
fn split(signs: &[char]) -> Vec<Bare> {
    let mut all = Vec::new();
    let mut start = 0;
    while let Some(&sign) = signs.get(start) {
        if sign == ' ' {
            start += 1;
            continue;
        }
        let end = if is_letter_or_digit(sign) {
            without_a_times_sign(signs, start, end_of_token(signs, start))
        } else {
            start + 1
        };
        let typed: String = signs[start..end].iter().collect();
        let (key, sort) = if !is_letter_or_digit(sign) {
            (String::new(), Sort::Mark(sign))
        } else if typed.contains(char::is_numeric) {
            (typed.to_lowercase(), Sort::Digits)
        } else {
            (name_key(&typed), Sort::Word)
        };
        // The point in "Php. 500" is a part of the money mark.
        let has_a_point = matches!(key.as_str(), "php" | "p") && is_point_before_a_number(signs, end);
        let end_of_all = end + usize::from(has_a_point);
        all.push(Bare {
            start,
            end,
            end_of_all,
            typed,
            key,
            sort,
        });
        start = end_of_all;
    }
    all
}

fn tokens(text: &str) -> Vec<Token> {
    let Plain { signs, places } = Plain::of(text);
    let mut tokens: Vec<Token> = Vec::new();
    let mut end_of_the_last_mark = None;
    for bare in split(&signs) {
        let Bare {
            start,
            end_of_all: end,
            typed,
            key,
            sort,
            ..
        } = bare;
        let parts_for_each = match sort {
            Sort::Word => after_tig(&key).and_then(|number| number_words(number.trim_start_matches('-'))),
            Sort::Digits | Sort::Mark(_) => None,
        };
        let is_plain_word = sort == Sort::Word && parts_for_each.is_none();
        // The one in "Php. 500" is a part of the money mark, and the one in "Feb.18" is no point of the number.
        let comes_after_a_point = end_of_the_last_mark == Some(start)
            || (signs[..start].ends_with(&['.']) && tokens.len() > 1 && is_point_of_a_month(&tokens, tokens.len() - 1));
        end_of_the_last_mark = (bare.end < end).then_some(end);
        tokens.push(Token {
            at: places[start].start..places[end - 1].end,
            has_its_point: is_short_form(&key) && signs.get(end) == Some(&'.'),
            has_a_dash_before: signs[..start].last().is_some_and(is_dash),
            has_a_dash_after: signs.get(end).is_some_and(is_dash),
            parts: is_plain_word.then(|| number_words(&key)).flatten(),
            parts_for_each,
            is_like_a_number: is_plain_word && is_like_a_number(&key),
            key,
            name: None,
            typed,
            is_in_a_name: false,
            is_money_mark: false,
            sort,
            has_a_sign_before: !comes_after_a_point && has_a_sign_before(&signs[..start]),
        });
    }
    tokens
}

fn find_the_marks(tokens: &mut [Token]) {
    for position in 0..tokens.len() {
        let token = &tokens[position];
        let is_p = token.key == "p" && !is_point_in_a_time(tokens, position + 1);
        tokens[position].is_money_mark = token.sort == Sort::Mark('₱')
            || token.is_word(is_money_word)
            || (is_p && (owner(tokens, position).is_some() || is_after_nearly_a_number(tokens, position)));
    }
}

/// A number and a word for money are never a name: an amount must not vanish. No name goes over the end of a sentence, and
/// the point in a listed name ends none.
fn find_the_names(text: &str, tokens: &mut [Token], ends: &mut [End], known: &Known) {
    let whole_names = known.whole_names(text);
    for position in 0..tokens.len() {
        let at = tokens[position].at.clone();
        let name = whole_names
            .iter()
            .find(|name| name.start <= at.start && at.end <= name.end);
        let is_whole = name.is_some();
        if name.is_some_and(|name| at.end < name.end) {
            ends[position] = End::No;
        }
        let token = &tokens[position];
        let can_be_one = token.sort == Sort::Word
            && !token.is_number()
            && !token.is_like_a_number
            && !token.is_money_mark
            && !ends_with_a_mark(&token.key);
        let before = (0..position)
            .rev()
            .take(FAR)
            .take_while(|at| ends[*at] != End::Sentence);
        let before = before.filter(|at| tokens[*at].sort != Sort::Mark('.'));
        let before = before.map(|at| tokens[at].said());
        let is_a_name = can_be_one && known.is_a_name_here(before, (&token.key, &token.typed), is_whole);
        tokens[position].is_in_a_name =
            is_whole && (tokens[position].is_number() || tokens[position].sort == Sort::Mark('.'));
        if is_a_name {
            tokens[position].name = Some(std::mem::take(&mut tokens[position].key));
        }
    }
}

fn is_after_nearly_a_number(tokens: &[Token], position: usize) -> bool {
    let before = position.checked_sub(1).map(|before| &tokens[before]);
    before.is_some_and(|before| before.is_like_a_number)
}

/// "Market-Php 500" is one word up to the number.
fn ends_with_a_mark(key: &str) -> bool {
    key.rsplit_once('-')
        .is_some_and(|(_, end)| is_money_word(end) || end == "p")
}

/// On which side of a money mark its number stands.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Side {
    After,
    Before,
}

/// The number that a money mark belongs to: the one right after it, and else the one right before it. "Pesos" belongs first
/// to the one before it.
fn owner(tokens: &[Token], mark: usize) -> Option<Side> {
    let has_one_after = tokens.get(mark + 1).is_some_and(Token::is_number);
    let has_one_before = match &tokens[..mark] {
        [.., number, na] if na.key == "na" => number.is_number(),
        [.., number] => number.is_number(),
        [] => false,
    };
    let is_before = has_one_before && (!has_one_after || tokens[mark].is_word(is_money_word_after_its_number));
    match (is_before, has_one_after) {
        (true, _) => Some(Side::Before),
        (false, true) => Some(Side::After),
        (false, false) => None,
    }
}

/// "3x ₱500" is 3, a sign for "times" and 500.
fn without_a_times_sign(signs: &[char], start: usize, end: usize) -> usize {
    let is_count = signs[start..end - 1].iter().all(char::is_ascii_digit);
    let has_it = end > start + 1 && is_count && matches!(signs[end - 1], 'x' | 'X');
    end - usize::from(has_it)
}

/// A point right after the word for money, with a number after it. "P.50" can be fifty centavos, so there it is a point of
/// the number.
fn is_point_before_a_number(signs: &[char], end: usize) -> bool {
    let is_digit = |position: usize| signs.get(position).is_some_and(char::is_ascii_digit);
    let has_a_space = signs.get(end + 1) == Some(&' ');
    let digits = end + 1 + usize::from(has_a_space);
    let is_whole = has_a_space || is_digit(digits + 2) || signs.get(digits + 1) == Some(&',');
    signs.get(end) == Some(&'.') && is_digit(digits) && is_whole
}

/// Where the token that begins at `start` ends. A sign stays in it when it stands between two digits, and a dash or an
/// apostrophe also between two letters.
fn end_of_token(signs: &[char], start: usize) -> usize {
    let mut end = start + 1;
    while let Some(next) = signs.get(end) {
        if is_letter_or_digit(*next) {
            end += 1;
            continue;
        }
        let is_inside = signs
            .get(end + 1)
            .is_some_and(|after| joins(&signs[start..end], *next, *after))
            && !is_mark_of_a_number(signs, end + 1);
        if !is_inside {
            break;
        }
        end += 2;
    }
    end
}

/// "Php 500" and "P500" in "Dodong-Php 500" and "Dodong-P500".
fn is_mark_of_a_number(signs: &[char], start: usize) -> bool {
    let word: String = signs[start..].iter().take_while(|sign| sign.is_alphabetic()).collect();
    let after = &signs[start + word.chars().count()..];
    let mut number = after.iter().skip_while(|sign| matches!(sign, '.' | ' '));
    let key = word.to_lowercase();
    (is_money_word(&key) || key == "p") && number.next().is_some_and(char::is_ascii_digit)
}

fn joins(token: &[char], sign: char, after: char) -> bool {
    let before = token.last().copied().unwrap_or(' ');
    if before.is_numeric() && after.is_numeric() {
        return !sign.is_whitespace() && !is_arrow(sign);
    }
    let are_letters = before.is_alphabetic() && after.is_alphabetic();
    let begins_a_number = || {
        let head: String = token.iter().take(5).collect::<String>().to_lowercase();
        before.is_alphabetic()
            && after.is_numeric()
            && matches!(head.as_str(), "tig" | "tag" | "tagda" | "alas" | "ika")
    };
    match sign {
        '\'' => are_letters,
        '-' => are_letters || begins_a_number(),
        _ => false,
    }
}

/// A minus, a plus, or a dash of any length.
fn is_dash(sign: &char) -> bool {
    matches!(
        sign,
        '-' | '+' | '\u{2014}' | '\u{2015}' | '\u{207B}' | '\u{2796}' | '\u{FE58}' | '\u{FE63}'
    )
}

/// Whether the signs before a number can make another number of it: "-500", ".50", "3 ,270". A sign for the money is
/// left out.
fn has_a_sign_before(before: &[char]) -> bool {
    let mut signs = before.iter().rev().copied().peekable();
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
fn end_of_number(tokens: &[Token], ends: &[End], start: usize) -> usize {
    if is_money_without_a_number(tokens, start) {
        return start + 1;
    }
    if !begins_a_number(tokens, ends, start) {
        return start;
    }
    let mut end = start + 1;
    if tokens[start].is_in_a_name || is_one_of_each(tokens, start) || is_named_by_the_word_before(tokens, start) {
        return end;
    }
    while let Some(length) = length_of_next_part(tokens, ends, end) {
        end += length;
    }
    end
}

/// "Alas 8 500", "alas otso 500", "Enero 8 500" and "table 5 500": the word before says what the first number is, so the
/// second one stands alone.
fn is_named_by_the_word_before(tokens: &[Token], start: usize) -> bool {
    let is_small = bare(&tokens[start].key).is_some_and(|number| number < 100);
    // "Table 5 Php 500": the mark belongs to the number after it, and in "table 50 pesos 300" to the one before it.
    let has_a_mark =
        tokens.get(start + 1).is_some_and(|next| next.is_money_mark) && owner(tokens, start + 1) == Some(Side::After);
    let next = tokens.get(start + 1 + usize::from(has_a_mark));
    let has_digits_after = next.is_some_and(|next| next.sort == Sort::Digits);
    let is_named = is_small && (is_a_label(tokens, start) || is_after_the_word_of_a_day(tokens, start));
    has_digits_after && (is_named || is_an_hour_in_words(tokens, start))
}

fn is_an_hour_in_words(tokens: &[Token], start: usize) -> bool {
    let hour = tokens[start].parts.as_deref();
    let is_hour = matches!(hour, Some([word]) if matches!(word.part, Part::Unit(_) | Part::Teen(10..=12)));
    is_hour
        && start
            .checked_sub(1)
            .is_some_and(|before| tokens[before].is_word(|word| word == "alas"))
}

fn is_after_the_word_of_a_day(tokens: &[Token], start: usize) -> bool {
    let names_a_day = |word: &str| matches!(word, "alas" | "ika") || is_any_month(word);
    let is_day = bare(&tokens[start].key).is_some_and(|day| day <= 31);
    is_day
        && start
            .checked_sub(1)
            .is_some_and(|before| tokens[before].is_word(names_a_day) || is_point_of_a_month(tokens, before))
}

/// The number of a line in a list, as in "1. Yelo 90" and "2) Sabon 250", or what looks like it, as in "1. 500".
fn is_a_list_number(tokens: &[Token], start: usize) -> bool {
    let is_line_end = |token: &Token| token.sort == Sort::Mark('\n');
    let has_more = tokens.get(start + 2).is_some_and(|next| !is_line_end(next));
    bare(&tokens[start].key).is_some_and(|number| number < 100)
        && start.checked_sub(1).is_none_or(|before| is_line_end(&tokens[before]))
        && matches!(tokens.get(start + 1).map(|sign| sign.sort), Some(Sort::Mark('.' | ')')))
        && has_more
}

/// "#5", "no. 5", "table 5" and "mesa 5".
fn is_a_label(tokens: &[Token], start: usize) -> bool {
    match &tokens[..start] {
        [.., no, point] if point.sort == Sort::Mark('.') => no.key == "no",
        [.., word] => {
            word.sort == Sort::Mark('#') || matches!(word.key.as_str(), "table" | "mesa" | "room" | "kwarto" | "no")
        }
        [] => false,
    }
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
fn is_part(tokens: &[Token], ends: &[End], position: usize) -> bool {
    let token = &tokens[position];
    if token.key == "grand" {
        let is_before_money = tokens.get(position + 1).is_some_and(|next| next.is_word(is_money_word));
        return is_before_money || is_last_word_of_its_clause(tokens, ends, position);
    }
    let comes_after_a_word = position
        .checked_sub(1)
        .is_some_and(|before| tokens[before].sort == Sort::Word);
    token.is_number() || (token.is_like_a_number && comes_after_a_word)
}

fn is_last_word_of_its_clause(tokens: &[Token], ends: &[End], position: usize) -> bool {
    let mut after = position + 1..tokens.len().min(position + 1 + FAR);
    let next = after.find(|after| !tokens[*after].is_word(is_filler));
    next.map_or(tokens.len() <= position + 1 + FAR, |next| ends[next] != End::No)
}

fn begins_a_number(tokens: &[Token], ends: &[End], start: usize) -> bool {
    let token = &tokens[start];
    let next = tokens.get(start + 1);
    match token.key.as_str() {
        // "Daan" alone is a road.
        "daan" | "raan" | "daang" | "raang" => next.is_some_and(|next| next.is_word(is_money_word)),
        "grand" => false,
        "a" | "an" => next.is_some_and(Token::is_scale) && is_part(tokens, ends, start + 1),
        _ if token.is_like_a_number && ends_with_a_scale(&token.key) => true,
        _ if token.is_like_a_number => {
            let joint = usize::from(next.is_some_and(|next| matches!(next.key.as_str(), "at" | "and" | "y")));
            let number = tokens.get(start + 1 + joint);
            number.is_some_and(|number| number.sort == Sort::Word && number.is_number())
                && is_part(tokens, ends, start + 1 + joint)
        }
        _ => token.is_number(),
    }
}

/// A word or a sign for money with no number beside it: what it names must not vanish.
fn is_money_without_a_number(tokens: &[Token], position: usize) -> bool {
    tokens[position].is_money_mark && owner(tokens, position).is_none()
}

/// How many tokens from `end` on are the small words before a scale or "half", with that word.
///
/// Decided: such a word never stands loose after a number, because "4 na raan" is not 4. The price is a question for
/// "Yelo 90 at kalahating kilo".
fn length_up_to_a_scale(tokens: &[Token], ends: &[End], end: usize) -> Option<usize> {
    let can_join = |at: &usize| {
        ends[*at] == End::No
            && (tokens[*at].is_word(joins_a_scale) || tokens[*at].is_money_mark || tokens[*at].sort == Sort::Mark('&'))
    };
    let scale = (end..tokens.len()).find(|at| !can_join(at))?;
    (tokens[scale].is_scale() && is_part(tokens, ends, scale)).then_some(scale + 1 - end)
}

/// How many tokens from `end` on still belong to the number before them.
fn length_of_next_part(tokens: &[Token], ends: &[End], end: usize) -> Option<usize> {
    let next = tokens.get(end)?;
    let before = &tokens[end - 1];
    let is_whole = before.ends_with_a_money_word() || before.is_no_money();
    if is_part(tokens, ends, end) {
        let has_its_own_sign = next.sort == Sort::Digits && next.key.starts_with('p');
        let is_apart = has_its_own_sign || is_whole || next.is_no_money();
        return (!is_apart).then_some(1);
    }
    if let Some(length) = length_up_to_a_scale(tokens, ends, end).filter(|_| !is_whole) {
        return Some(length);
    }
    let after = tokens.get(end + 1)?;
    if next.sort == Sort::Mark(',') && ends[end] == End::No {
        return Some(2);
    }
    // "Ninety point five" is one number with decimals in words.
    if next.key == "point" && after.is_number() {
        return Some(2);
    }
    if next.is_times() {
        let mark = usize::from(after.is_money_mark);
        let is_digits = tokens.get(end + 1 + mark).is_some_and(|each| each.sort == Sort::Digits);
        return (before.sort == Sort::Digits && !before.is_no_money() && is_digits).then_some(2 + mark);
    }
    if before.sort != Sort::Word {
        return None;
    }
    let goes_on = match next.key.as_str() {
        "at" | "and" | "y" => is_part(tokens, ends, end + 1),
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
        && number.is_number()
        && is_part(tokens, ends, end + 1 + has_a_joint);
    is_inside.then_some(1 + has_a_joint)
}

/// "Dalawang" waits for the word that it counts. An amount below ten in words is rare, so it is no name of a cost.
fn is_unfinished(token: &Token) -> bool {
    let parts = token.parts.as_deref();
    parts.is_some_and(|parts| matches!(parts, [word] if matches!(word.part, Part::Unit(2..))))
}

fn ends_a_part(sign: char) -> bool {
    matches!(sign, ',' | '.' | ';' | '!' | '?' | '(' | ')' | '\n')
}

/// The tokens of one number, with the ones around it.
struct Run<'a> {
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

    fn token_before(&self, distance: usize) -> Option<&Token> {
        self.tokens.get(self.start.checked_sub(distance)?)
    }

    /// How the number is read without the signals around it, and whether it says by itself that it is for each.
    fn read(&self) -> (Reading, bool) {
        // "8p.m."
        if !self.token_before(1).is_some_and(|token| token.is_money_mark)
            && matches!(self.own(), [only] if only.key.strip_suffix(['a', 'p']).is_some_and(is_hour_of_a_day))
            && is_point_in_a_time(self.tokens, self.end)
        {
            return (Reading::NotMoney(NotMoney::Time), false);
        }
        if is_a_label(self.tokens, self.start) && is_named_by_the_word_before(self.tokens, self.start) {
            return (Reading::NotMoney(NotMoney::Label), false);
        }
        let (reading, is_for_each) = self.form();
        let is_money = self.has_a_money_mark();
        if !is_money && is_a_list_number(self.tokens, self.start) && self.own().len() == 1 {
            return (self.as_a_list_number(), false);
        }
        if !is_money && (self.own()[0].is_in_a_name || self.is_a_label_before_a_sign()) {
            return (UNCLEAR, false);
        }
        if matches!(reading, Reading::NotMoney(_)) || reading == IS_IT_MONEY {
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
            return (if is_money { reading.without_doubt() } else { reading }, true);
        }
        if !is_money && self.adds_a_small_number() && self.has_a_word_after(0) {
            return (UNCLEAR, false);
        }
        // "One peso 50": the word for one is no article before a word for money.
        let is_before_a_mark = is_money_word(self.after(1));
        // "90 pesos 3 kilo": the word between two numbers does not make an amount of what is counted.
        let is_between = is_money_word(self.before(1)) && self.token_before(2).is_some_and(Token::is_number);
        if is_between && self.counted_thing().is_some() {
            return (UNCLEAR, false);
        }
        if is_money || (is_before_a_mark && matches!(reading, Reading::Weak(_))) {
            return (reading.without_doubt(), false);
        }
        (self.as_a_count().or_else(|| self.as_a_date()).unwrap_or(reading), false)
    }

    /// Before a number or a signal it can be a short amount too.
    fn as_a_list_number(&self) -> Reading {
        let is_plain = |next: &Token| {
            next.sort == Sort::Word && !next.is_number() && !next.is_money_mark && !is_a_signal(&next.key, &next.typed)
        };
        if self.token_after(2).is_some_and(is_plain) {
            Reading::NotMoney(NotMoney::Label)
        } else {
            UNCLEAR
        }
    }

    /// "Table 5, 500", "mesa 5: ₱500" and "room 5 - 500".
    fn is_a_label_before_a_sign(&self) -> bool {
        let has_a_sign = matches!(
            self.token_after(1).map(|sign| sign.sort),
            Some(Sort::Mark(',' | ':' | '-'))
        );
        let mark = usize::from(self.token_after(2).is_some_and(|token| token.is_money_mark));
        self.small().is_some()
            && is_a_label(self.tokens, self.start)
            && has_a_sign
            && self.token_after(2 + mark).is_some_and(Token::is_number)
    }

    /// Whether a word after the number can be a part of it that no list knows: nearly a scale, a word after the linker of a
    /// number in words, or the last words of its clause. Another label and its number can follow.
    fn is_before_a_strange_word(&self, reading: &Reading, ends: &[End]) -> bool {
        let is_one = match reading {
            Reading::One(_) => true,
            Reading::Weak(_) => false,
            Reading::Choose(_) | Reading::Apart { .. } | Reading::Ask(_) | Reading::NotMoney(_) => return false,
        };
        if self.is_before_a_loose_scale(ends) {
            return true;
        }
        let mut after = (self.end..self.tokens.len())
            .take_while(|at| ends[*at] == End::No)
            .map(|at| &self.tokens[at])
            .skip_while(|token| token.is_word(is_harmless));
        let Some(next) = after.next() else { return false };
        // "3 box" can count boxes, also when "box at home" is a place of the list.
        if is_one && next.name.as_deref().is_some_and(is_counted) {
            return true;
        }
        let leaves_it = next.name.is_some() || next.is_money_mark || leaves_the_number(&next.key, &next.typed);
        if !is_one || next.sort != Sort::Word || next.is_number() || leaves_it {
            return false;
        }
        let has_a_linker = self
            .own()
            .last()
            .is_some_and(|last| last.is_word(|word| word.ends_with("ng")));
        has_a_linker || !after.any(Token::is_number)
    }

    /// "Kaha 3 tawsan", "4 na libu" and "isang buong daan", over small words and words with a linker.
    fn is_before_a_loose_scale(&self, ends: &[End]) -> bool {
        let is_between = |token: &&Token| {
            let can_join = |word: &str| joins_a_scale(word) || word.ends_with("ng");
            token.is_money_mark || token.sort == Sort::Mark('&') || (!token.is_number() && token.is_word(can_join))
        };
        let scale = (self.end..self.tokens.len())
            .take_while(|at| ends[*at] == End::No)
            .map(|at| &self.tokens[at])
            .find(|token| token.is_word(is_nearly_a_scale) || !is_between(token));
        scale.is_some_and(|scale| scale.is_word(is_nearly_a_scale) || (scale.is_scale() && scale.key != "grand"))
    }

    /// "Limang daan at dalawang", where the last part can also count what comes next.
    fn adds_a_small_number(&self) -> bool {
        let parts = self
            .own()
            .iter()
            .flat_map(|token| match (token.key.as_str(), &token.parts) {
                ("at" | "and" | "y", _) => vec![Part::At],
                (_, Some(parts)) => parts.iter().map(|word| word.part).collect(),
                (_, None) => Vec::new(),
            });
        let parts: Vec<Part> = parts.collect();
        let joint = parts.iter().rposition(|part| matches!(part, Part::At | Part::And));
        let is_small = |part: &Part| matches!(part, Part::Unit(_) | Part::Teen(_) | Part::Tens(_));
        joint.is_some_and(|joint| parts[joint + 1..].iter().all(is_small))
    }

    fn has_a_word_after(&self, distance: usize) -> bool {
        let after = self.tokens.iter().skip(self.end + distance);
        first_with_a_meaning(after)
            .is_some_and(|next| next.sort == Sort::Word && !next.is_number() && next.each().is_none())
    }

    fn has_a_money_mark(&self) -> bool {
        let owns = |mark: usize, side: Side| {
            let is_one = self.tokens.get(mark).is_some_and(|token| token.is_money_mark);
            is_one && owner(self.tokens, mark) == Some(side)
        };
        self.own().iter().any(Token::has_a_money_word)
            || self.start.checked_sub(1).is_some_and(|mark| owns(mark, Side::After))
            || owns(self.end, Side::Before)
            || (self.after(1) == "na" && owns(self.end + 1, Side::Before))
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
            [count, by, mark, each] if by.is_times() && mark.is_money_mark => {
                (read_times(&count.key, &each.key), false)
            }
            [number, scale] if number.sort == Sort::Digits && scale.sort == Sort::Word => {
                (read_scaled(number, scale), false)
            }
            // "4 na raan".
            [number, na, scale] if number.sort == Sort::Digits && na.key == "na" && scale.sort == Sort::Word => {
                (read_scaled(number, scale), false)
            }
            [first, second] if first.sort == Sort::Digits && second.sort == Sort::Digits => {
                (Self::read_thousands(first, second, 1), false)
            }
            [first, comma, second] if comma.sort == Sort::Mark(',') => (Self::read_thousands(first, second, 3), false),
            words => read_words(words),
        }
    }

    /// "3 270" and "1, 500" are asked as 3,270 or as 3 and 270. `longest` is for the digits before the space.
    ///
    /// Decided: it is never read alone, because an hour, a day, a table or a count before an amount looks the same. The
    /// price is a question for who writes thousands with a space.
    fn read_thousands(first: &Token, second: &Token, longest: usize) -> Reading {
        let digits = first.digits();
        let is_first = digits.len() <= longest && !digits.starts_with('0') && is_all_digits(digits);
        let joined = Amount::of(&format!("{digits},{}", second.key));
        let is_thousands = is_first && is_a_group(&second.key);
        match (joined, Amount::of(digits), Amount::of(&second.key)) {
            (Some(joined), Some(first), Some(second)) if is_thousands => Reading::Apart {
                joined,
                apart: [first, second],
            },
            _ => UNCLEAR,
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
        let before = self.tokens[..self.start].iter().rev().take(FAR);
        let marks = before.clone().take_while(|token| token.is_money_mark);
        let ends_with_a_mark = |token: &Token| token.is_word(ends_with_a_mark);
        let has_a_dash_before = marks
            .clone()
            .any(|mark| mark.has_a_dash_before || ends_with_a_mark(mark))
            || before.clone().nth(marks.count()).is_some_and(ends_with_a_mark);
        let mark_after = self.token_after(1).filter(|token| token.is_money_mark);
        let has_a_dash_after = self.own().last().is_some_and(|token| token.has_a_dash_after)
            || mark_after.is_some_and(|mark| mark.has_a_dash_after);
        self.own()[0].has_a_sign_before
            || self.own()[0].has_a_dash_before
            || has_a_dash_before
            || has_a_dash_after
            || changes(self.token_before(1))
            || changes(self.token_after(1))
            || (changes_the_number(self.after(1)) && self.after(1) != "grand")
            || matches!(self.before(1), "minus" | "less")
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
        let says_so = has_points || self.before(1) == "alas" || matches!(self.after(1), "am" | "pm" | "o'clock");
        ((is_hour || self.is_an_hour_with_a_point()) && says_so).then_some(NotMoney::Time)
    }

    /// "8.30", which can be a price too.
    fn is_an_hour_with_a_point(&self) -> bool {
        matches!(self.own(), [only] if only.key.contains('.') && is_hour_of_a_day(&only.key))
    }

    /// A day beside a month, a year after a day, and an hour before a part of the day. Only the form of a date makes them no
    /// money: see `find_the_dates`.
    ///
    /// Decided: next to a month that is also another word a day needs its year, because "may 20" can be an amount. The
    /// price is a question for a day in June without its year.
    fn as_a_date(&self) -> Option<Reading> {
        let before = (0..self.start)
            .rev()
            .filter(|at| !is_point_of_a_month(self.tokens, *at));
        let before: Vec<&Token> = before.map(|at| &self.tokens[at]).take(5).collect();
        let is_to =
            |token: &Token| token.sort == Sort::Mark('-') || token.is_word(|to| matches!(to, "to" | "hanggang"));
        let ends_a_range = matches!(before[..], [to, day, month, ..] if is_to(to) && is_month_and_day(month, day));
        let without_a_comma = match before.as_slice() {
            [comma, rest @ ..] if comma.sort == Sort::Mark(',') => rest,
            all => all,
        };
        let comes_after_a_day = match without_a_comma {
            [last, to, first, month, ..] if is_to(to) => is_day(last) && is_month_and_day(month, first),
            [second, first, ..] => is_month_and_day(first, second),
            _ => false,
        };
        let comes_after_a_month = without_a_comma.first().is_some_and(|month| month.is_word(is_any_month));
        let is_in_this_century = |year: &Token| bare(&year.key).is_some_and(|year| (2000..2100).contains(&year));
        let is_a_year = matches!(self.own(), [year] if (comes_after_a_day && is_year(year)) || (comes_after_a_month && is_in_this_century(year)));
        let month_after = if self.after(1) == "ng" {
            self.after(2)
        } else {
            self.after(1)
        };
        // Also over the point of a month that ends its sentence: "Kaha Dec. 24".
        let point = self.start.checked_sub(1);
        let is_near = point.is_some_and(|point| is_point_of_a_month(self.tokens, point))
            || self.before(1) == "ika"
            || is_any_month(self.before(1))
            || is_any_month(month_after);
        let small = self.small();
        let is_a_day = self.own()[0].sort == Sort::Digits && small.is_some_and(|day| (1..=31).contains(&day));
        let are_days = matches!(self.own(), [days] if is_a_range_of_days(&days.key));
        let is_day = (is_a_day && (is_near || ends_a_range)) || (are_days && is_near);
        let has_ng = self.after(1) == "ng";
        let part = if has_ng { self.after(2) } else { self.after(1) };
        let is_small_hour = small.is_some_and(|hour| (1..=12).contains(&hour)) && has_ng && is_part_of_the_day(part);
        let is_hour = is_small_hour
            || (self.is_an_hour_with_a_point() && (is_part_of_the_day(part) || matches!(part, "noon" | "nn")));
        (is_a_year || is_day || is_hour).then_some(IS_IT_MONEY)
    }

    /// The thing that the number counts, with its distance, and whether a linker binds the number to it.
    fn counted_thing(&self) -> Option<(&str, usize, bool)> {
        let has_na = self.after(1) == "na";
        let distance = if has_na { 2 } else { 1 };
        let thing = self.after(distance);
        let is_bound = has_na || (self.own()[0].sort == Sort::Word && self.own()[0].key.ends_with("ng"));
        (is_counted(thing) || has_a_second_meaning(thing)).then_some((thing, distance, is_bound))
    }

    /// The thing in "90 kilo", "₱90 kilo" and "90 pesos na kilo", with its distance.
    fn thing_after(&self) -> Option<(&str, usize)> {
        let has_a_mark_after = self.token_after(1).is_some_and(|token| token.is_money_mark);
        let distance = 1 + usize::from(has_a_mark_after);
        let distance = distance + usize::from(self.after(distance) == "na");
        let thing = self.after(distance);
        let is_no_cost = is_measure(thing) || (is_counted(thing) && !can_name_a_cost(thing));
        is_no_cost.then_some((thing, distance))
    }

    /// A number before something that is counted. In words with a linker it is a count, and else the whole text says it: see
    /// `find_the_count`.
    ///
    /// Decided: a linker, as in "tatlong washer", binds the number to the thing, so there a label before it does not matter.
    /// The price is that "tatlong washer" is never three pesos for the washer. A word after the thing makes another thing of
    /// it, as in "tatlong motor oil".
    fn as_a_count(&self) -> Option<Reading> {
        let (thing, distance, is_bound) = self.counted_thing()?;
        let has_no_amount = self.begins_a_part() && !self.is_a_number_after(distance);
        let is_sure = is_bound
            && self.own()[0].sort == Sort::Word
            && !self.has_a_word_after(distance)
            && (is_counted(thing) || has_no_amount);
        let is_one = self.own()[0].sort == Sort::Word && self.small() == Some(1);
        match (self.is_a_quantity() && is_sure, is_one) {
            (true, _) => Some(Reading::NotMoney(NotMoney::Count)),
            (false, true) => None,
            (false, false) => Some(UNCLEAR),
        }
    }

    /// What an amount for each after this number is multiplied by, when the number is a count.
    fn quantity(&self) -> Option<Quantity> {
        let only = &self.own()[0];
        let unit_key = match self.counted_thing() {
            _ if self.own().len() == 1 && only.is_no_money() => {
                only.key.trim_start_matches(|sign: char| !sign.is_alphabetic())
            }
            Some((thing, ..)) => thing,
            None => return None,
        };
        Some(Quantity {
            count: self
                .small()
                .or_else(|| bare(only.key.trim_end_matches(char::is_alphabetic))),
            can_count: self.is_a_quantity() && !self.can_be_another_number(),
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
    (first.is_word(is_any_month) && is_day(second))
        || (second.is_word(is_any_month) && (is_day(first) || first.key == "ng"))
}

fn is_day(token: &Token) -> bool {
    bare(&token.key).is_some_and(|day| day <= 31)
        || is_a_range_of_days(&token.key)
        || (token.sort == Sort::Digits && read_digits(&token.key).0 == IS_IT_MONEY)
}

/// "18-20".
fn is_a_range_of_days(key: &str) -> bool {
    let is_day = |day: &str| bare(day).is_some_and(|day| day <= 31);
    key.split_once('-')
        .is_some_and(|(first, last)| is_day(first) && is_day(last))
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
        "tig" | "tig-" | "tag" | "tag-" | "tagda" | "tagda-" if tail.is_empty() => (read_plain(body), true),
        "alas" | "alas-" if tail.is_empty() && is_hour_of_a_day(body) => (Reading::NotMoney(NotMoney::Time), false),
        "ika" | "ika-" if tail.is_empty() && bare(body).is_some_and(|day| day <= 31) => (IS_IT_MONEY, false),
        _ => unclear,
    }
}

fn read_body(body: &str, tail: &str) -> Reading {
    match tail {
        "" => read_signs(body),
        "k" => read_times_thousand(body),
        "am" | "pm" if is_hour_of_a_day(body) => Reading::NotMoney(NotMoney::Time),
        "st" | "nd" | "rd" | "th" if bare(body).is_some_and(|day| day <= 31) => IS_IT_MONEY,
        _ if is_money_word(tail) || tail == "p" => read_signs(body),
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
    if body.contains(':') && is_hour_of_a_day(body) {
        return Reading::NotMoney(NotMoney::Time);
    }
    if is_date(body) {
        return IS_IT_MONEY;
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

/// Also with a point before the minutes, so it needs a word for the time beside it.
fn is_hour_of_a_day(text: &str) -> bool {
    let (hour, minutes) = text.split_once([':', '.']).unwrap_or((text, "00"));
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
