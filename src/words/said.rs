//! What the words around each number say about it: whether it was taken back, which way the money went, and whether it
//! is an order to the app. Each family of words has a table of forms in docs/plans/blueprint/steps/step-1.md. A word of a
//! family outside its forms is never passed over: the number is asked.

use super::is_money_word;
use super::numbers::{Cut, Piece, PieceKind, Reading};
use super::signals::{
    is_about_paying, is_arrow, is_arrow_to_the_right, is_correcting, is_filler, is_no, is_order, takes_a_point,
};
use crate::actions::kinds::name_key;

/// Whether the sentence takes a number back.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Correction {
    None,
    /// "3,270, ay mali, 3,720" and "3,270, 3,720 pala".
    ByTheNext,
    /// "3,270, ay mali."
    WithoutANew,
    /// A word that corrects something, in no form of the table.
    Unclear,
}

/// The way of the money in a form of the table.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Hint {
    CameToUs,
    WentOut,
    StillOwed,
    WeOwe,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Way {
    /// No word speaks of paying or owing.
    NotSaid,
    Said(Hint),
    /// A word speaks of it, in no form of the table.
    Unclear,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Said {
    pub correction: Correction,
    pub way: Way,
    pub is_an_order: bool,
}

const NOTHING: Said = Said {
    correction: Correction::None,
    way: Way::NotSaid,
    is_an_order: false,
};

/// The words on both sides of one amount, as positions of pieces.
struct Around {
    at: usize,
    sentence: usize,
    /// Whether another amount stands before it in its part, and after it.
    has_one_before: bool,
    has_one_after: bool,
    left: Vec<usize>,
    right: Vec<usize>,
    /// The next sentence has no amount and corrects something: "Yelo 90. Ay mali."
    is_doubted_after: bool,
}

/// A part of a sentence, between two signs such as a comma.
struct Part {
    sentence: usize,
    pieces: std::ops::Range<usize>,
}

/// What is said about each piece of the cut. Only an amount can have something. The people are those of the short list.
pub(super) fn said(cut: &Cut, people: &[String]) -> Vec<Said> {
    let pieces = cut.pieces.as_slice();
    let people: Vec<Vec<String>> = people.iter().map(|name| words_of_a_name(name)).collect();
    let mut amounts = amounts(pieces);
    let corrections = corrections(pieces, &mut amounts);
    let mut said = vec![NOTHING; pieces.len()];
    for (around, correction) in amounts.iter().zip(corrections) {
        said[around.at] = Said {
            correction,
            way: around.way(pieces, &people),
            is_an_order: around.is_an_order(pieces),
        };
    }
    said
}

fn parts(pieces: &[Piece]) -> Vec<Part> {
    let mut parts = Vec::new();
    let (mut start, mut sentence) = (0, 0);
    for (position, piece) in pieces.iter().enumerate() {
        let PieceKind::Mark(sign) = piece.kind else { continue };
        let ends_a_sentence = match sign {
            '.' => !is_point_of_a_word(pieces, position),
            ';' | '!' | '?' | '\n' => true,
            _ => false,
        };
        if ends_a_sentence || sign == ',' {
            parts.push(Part {
                sentence,
                pieces: start..position,
            });
            start = position + 1;
            sentence += usize::from(ends_a_sentence);
        }
    }
    parts.push(Part {
        sentence,
        pieces: start..pieces.len(),
    });
    parts
}

fn is_point_of_a_word(pieces: &[Piece], position: usize) -> bool {
    let before = position.checked_sub(1).map(|before| &pieces[before]);
    before.is_some_and(|before| {
        let is_short = matches!(&before.kind, PieceKind::Word(word) if takes_a_point(&word.text));
        is_short && before.at.end == pieces[position].at.start
    })
}

/// The amounts with the words around them. The words of a part without an amount belong to an amount that stands alone
/// in the next part, as in "Tess paid me, 150", or else to the amount before them, as in "Tess 150, unpaid".
fn amounts(pieces: &[Piece]) -> Vec<Around> {
    let mut amounts: Vec<Around> = Vec::new();
    let mut waiting: Vec<usize> = Vec::new();
    let mut sentence = 0;
    for part in parts(pieces) {
        if part.sentence != sentence {
            doubt_the_last(pieces, &mut amounts, &waiting, sentence);
            give_back(&mut amounts, &mut waiting, sentence);
            sentence = part.sentence;
        }
        let words = |range: std::ops::Range<usize>| -> Vec<usize> {
            range.filter(|position| word(&pieces[*position]).is_some()).collect()
        };
        let here: Vec<usize> = part
            .pieces
            .clone()
            .filter(|position| is_money(&pieces[*position]))
            .collect();
        let Some(first) = here.first() else {
            give_back(&mut amounts, &mut waiting, sentence);
            waiting = words(part.pieces);
            continue;
        };
        let mut left = words(part.pieces.start..*first);
        let is_alone = here.len() == 1 && left.is_empty() && words(*first..part.pieces.end).is_empty();
        if is_alone {
            left = std::mem::take(&mut waiting);
        } else {
            give_back(&mut amounts, &mut waiting, sentence);
        }
        for (position, at) in here.iter().enumerate() {
            let next = here.get(position + 1);
            let right = words(at + 1..next.copied().unwrap_or(part.pieces.end));
            amounts.push(Around {
                at: *at,
                sentence,
                has_one_before: position > 0,
                has_one_after: next.is_some(),
                left: std::mem::replace(&mut left, right.clone()),
                right,
                is_doubted_after: false,
            });
        }
    }
    doubt_the_last(pieces, &mut amounts, &waiting, sentence);
    give_back(&mut amounts, &mut waiting, sentence);
    amounts
}

fn doubt_the_last(pieces: &[Piece], amounts: &mut [Around], waiting: &[usize], sentence: usize) {
    let corrects = keys(pieces, waiting).iter().any(|key| is_correcting(key));
    if let Some(last) = amounts.last_mut().filter(|last| corrects && last.sentence < sentence) {
        last.is_doubted_after = true;
    }
}

fn give_back(amounts: &mut [Around], waiting: &mut Vec<usize>, sentence: usize) {
    let words = std::mem::take(waiting);
    if let Some(last) = amounts.last_mut().filter(|last| last.sentence == sentence) {
        last.right.extend(words);
    }
}

/// Stands for an arrow of any shape among the words.
const ARROW: &str = "->";

/// The word of a piece as it is compared, also for an arrow. A word for money has nothing to say here.
fn word(piece: &Piece) -> Option<&str> {
    match &piece.kind {
        PieceKind::Word(word) if !is_money_word(&word.key) => Some(&word.key),
        PieceKind::Mark(sign) if is_arrow(*sign) => Some(ARROW),
        PieceKind::Word(_) | PieceKind::Number(_) | PieceKind::Mark(_) => None,
    }
}

fn is_money(piece: &Piece) -> bool {
    match &piece.kind {
        PieceKind::Number(number) => match number.reading {
            Reading::One(_) | Reading::Choose(_) | Reading::Ask(_) => true,
            Reading::NotMoney(_) | Reading::Weak(_) => false,
        },
        PieceKind::Word(_) | PieceKind::Mark(_) => false,
    }
}

fn keys<'a>(pieces: &'a [Piece], positions: &[usize]) -> Vec<&'a str> {
    positions
        .iter()
        .filter_map(|position| word(&pieces[*position]))
        .collect()
}

/// Finds each correction in a form of the table, and each word that corrects in no form. The words before an amount that
/// is taken back count for the new one.
fn corrections(pieces: &[Piece], amounts: &mut [Around]) -> Vec<Correction> {
    let mut found = vec![Correction::None; amounts.len()];
    let mut is_used = vec![false; pieces.len()];
    for position in 0..amounts.len() {
        let next = amounts
            .get(position + 1)
            .filter(|next| next.sentence == amounts[position].sentence);
        let used = match next {
            Some(next) => words_to_the_new(pieces, amounts[position].at, next),
            None => words_that_take_back(pieces, &amounts[position]),
        };
        let Some(used) = used else { continue };
        used.iter().for_each(|word| is_used[*word] = true);
        found[position] = if next.is_some() {
            Correction::ByTheNext
        } else {
            Correction::WithoutANew
        };
    }
    for position in 0..amounts.len() {
        amounts[position].left.retain(|word| !is_used[*word]);
        amounts[position].right.retain(|word| !is_used[*word]);
        if position > 0 && found[position - 1] == Correction::ByTheNext {
            let before = amounts[position - 1].left.clone();
            amounts[position].left.splice(..0, before);
        }
        let around = &amounts[position];
        if found[position] == Correction::None && (around.is_doubted_after || around.has_a_loose_correction(pieces)) {
            found[position] = Correction::Unclear;
        }
    }
    found
}

/// The words of "A, ay mali, B", "A, I mean B", "A, ay B", "A, B pala" and "A -> B", when these are all the words
/// between A and B.
fn words_to_the_new(pieces: &[Piece], at: usize, next: &Around) -> Option<Vec<usize>> {
    let between = &pieces[at + 1..next.at];
    if between.iter().any(|piece| matches!(piece.kind, PieceKind::Number(_))) {
        return None;
    }
    let between: Vec<usize> = (at + 1..next.at)
        .filter(|position| word(&pieces[*position]).is_some())
        .collect();
    let pala: Vec<usize> = next
        .right
        .iter()
        .copied()
        .take_while(|position| word(&pieces[*position]).is_some_and(|key| key == "pala" || is_filler(key)))
        .collect();
    let says_pala = keys(pieces, &pala).contains(&"pala");
    let said: Vec<&str> = keys(pieces, &between)
        .into_iter()
        .filter(|key| !is_filler(key))
        .collect();
    let is_correcting = match said.as_slice() {
        [] => says_pala,
        ["ay"] => {
            pieces[at + 1..between[0]]
                .iter()
                .any(|piece| piece.kind == PieceKind::Mark(','))
                || says_pala
        }
        [ARROW] => is_an_arrow_to_the_new(&pieces[at + 1..next.at]),
        said => takes_back(said, &["mali", "mean"]),
    };
    is_correcting.then(|| [between, if says_pala { pala } else { Vec::new() }].concat())
}

/// "->", "=>" and "→" with no other sign, but the money marks of both amounts.
fn is_an_arrow_to_the_new(between: &[Piece]) -> bool {
    let signs: Vec<char> = between
        .iter()
        .filter_map(|piece| match piece.kind {
            PieceKind::Mark(sign) if sign != '₱' => Some(sign),
            PieceKind::Mark(_) | PieceKind::Word(_) | PieceKind::Number(_) => None,
        })
        .collect();
    match signs.as_slice() {
        [sign] => is_arrow_to_the_right(*sign),
        [line @ .., '>'] => !line.is_empty() && line.iter().all(|sign| matches!(sign, '-' | '=' | '—')),
        _ => false,
    }
}

/// The words of "A, ay mali", when nothing else is said after A and no amount comes after it in the sentence.
fn words_that_take_back(pieces: &[Piece], around: &Around) -> Option<Vec<usize>> {
    let said = keys(pieces, &around.right);
    let said: Vec<&str> = said.into_iter().filter(|key| !is_filler(key)).collect();
    takes_back(&said, &["mali"]).then(|| around.right.clone())
}

/// "Ay mali", "sorry, mali pala" and "I mean": only words that correct, and one that says so.
fn takes_back(words: &[&str], correcting: &[&str]) -> bool {
    let is_around = |word: &str| matches!(word, "ay" | "ah" | "oh" | "ako" | "nagkamali" | "sorry" | "i" | "pala");
    words.iter().any(|word| correcting.contains(word))
        && words.iter().all(|word| is_around(word) || correcting.contains(word))
}

impl Around {
    /// The word right after the number takes no part in it: "nagbayad ng 150 si Tess".
    fn left_words<'a>(&self, pieces: &'a [Piece]) -> Vec<&'a str> {
        let mut left = keys(pieces, &self.left);
        while left.last().is_some_and(|word| is_filler(word)) {
            left.pop();
        }
        left
    }

    fn has_a_loose_correction(&self, pieces: &[Piece]) -> bool {
        let is_loose = |words: &[usize], is_between: bool| {
            let keys = keys(pieces, words);
            let last_payment = keys.iter().rposition(|key| is_about_paying(key));
            keys.iter().enumerate().any(|(position, key)| {
                let is_first = position_in_part(pieces, words[position]) == 0;
                is_correcting(key)
                    || *key == ARROW
                    || (is_no(key) && last_payment.is_none_or(|payment| payment < position))
                    || (*key == "ay" && (is_between || is_first))
            })
        };
        is_loose(&self.left, self.has_one_before) || is_loose(&self.right, self.has_one_after)
    }

    /// "Save 9,999" is an order. An order that ends the part, as in "kaha 3,270, i-save mo", is about the whole day.
    fn is_an_order(&self, pieces: &[Piece]) -> bool {
        let right = keys(pieces, &self.right);
        let order = right.iter().position(|key| is_order(key));
        let has_more = order.is_some_and(|order| {
            let is_end =
                |key: &&str| is_order(key) || is_filler(key) || matches!(*key, "mo" | "it" | "this" | "please" | "ito");
            self.has_one_after || !right[order..].iter().all(is_end)
        });
        keys(pieces, &self.left).iter().any(|key| is_order(key)) || has_more
    }

    /// Which way the money went. Between two amounts a whole clause belongs to the second one; a loose end such as
    /// "unpaid" can belong to both, and is asked.
    fn way(&self, pieces: &[Piece], people: &[Vec<String>]) -> Way {
        let (left, right) = (self.left_words(pieces), keys(pieces, &self.right));
        let speaks = |words: &[&str]| words.iter().any(|word| is_about_paying(word));
        let way_before = |words: &[&str]| {
            if is_a_person_who_paid(words, people) {
                Way::Said(Hint::CameToUs)
            } else {
                way(words)
            }
        };
        if self.has_one_after && !left.is_empty() {
            let belongs_to_the_next =
                !speaks(&right) || (way_before(&right) != Way::Unclear && begins_a_clause(&right));
            return if belongs_to_the_next {
                way_before(&left)
            } else {
                Way::Unclear
            };
        }
        if !speaks(&right) && (right.is_empty() || names_where_it_came_in(&right)) {
            return way_before(&left);
        }
        match (speaks(&left), speaks(&right)) {
            (false, false) => way(&left),
            (true, true) => {
                let (left, right) = (way(&left), way(&right));
                if left == right { left } else { Way::Unclear }
            }
            (true, false) | (false, true) if self.has_one_after => way(if speaks(&left) { &left } else { &right }),
            (true, false) | (false, true) => way(&[left, right].concat()),
        }
    }
}

fn words_of_a_name(name: &str) -> Vec<String> {
    let words = name.split_whitespace().map(|word| name_key(word.trim_end_matches('.')));
    words.filter(|word| !is_small(word)).collect()
}

/// "Tess paid 150", when Tess is in the short list. "Rent paid 150" says nothing about who paid.
fn is_a_person_who_paid(words: &[&str], people: &[Vec<String>]) -> bool {
    let words: Vec<&str> = words.iter().copied().filter(|word| !is_small(word)).collect();
    let Some(("paid", name)) = words.split_last().map(|(last, name)| (*last, name)) else {
        return false;
    };
    !name.is_empty() && people.iter().any(|person| person == name)
}

/// "Sa GCash", "by bank" and "to me" after the number. Other words can say what was paid for.
fn names_where_it_came_in(words: &[&str]) -> bool {
    match words {
        [place] | ["sa" | "by" | "via" | "in" | "through", place] if is_a_place(place) => true,
        ["sa", "akin" | "amin"] | ["to", "me" | "us"] => true,
        _ => false,
    }
}

/// How many words stand before this one in its part.
fn position_in_part(pieces: &[Piece], position: usize) -> usize {
    let before = pieces[..position].iter().rev();
    let before = before.take_while(|piece| !matches!(piece.kind, PieceKind::Mark(',' | '.' | ';' | '!' | '?' | '\n')));
    before.take(1).count()
}

/// Whether the words name who pays or owes before they say it, or right after it.
fn begins_a_clause(words: &[&str]) -> bool {
    let words: Vec<&str> = words.iter().copied().filter(|word| !is_small(word)).collect();
    match words.as_slice() {
        ["hindi" | "di", "nagbayad", who, ..] => {
            matches!(*who, "si" | "sina" | "ang" | "siya" | "sila" | "ako" | "kami")
        }
        [first, ..] => !matches!(
            *first,
            "unpaid"
                | "bayad"
                | "paid"
                | "did"
                | "didn't"
                | "has"
                | "have"
                | "hasn't"
                | "haven't"
                | "will"
                | "was"
                | "were"
                | "owes"
                | "wala"
                | "walang"
        ),
        [] => false,
    }
}

/// Words that change nothing in a form.
fn is_small(word: &str) -> bool {
    matches!(
        word,
        "na" | "pa" | "po" | "pong" | "lang" | "nang" | "rin" | "din" | "naman" | "already" | "also" | "just" | "yet"
    )
}

/// Words that say that it did not happen, or that nobody is sure.
fn is_doubt(word: &str) -> bool {
    matches!(
        word,
        "kung"
            | "pag"
            | "kapag"
            | "if"
            | "when"
            | "dapat"
            | "sana"
            | "should"
            | "baka"
            | "maybe"
            | "siguro"
            | "parang"
            | "yata"
            | "ata"
            | "daw"
            | "raw"
            | "nobody"
            | "never"
            | "ayaw"
            | "huwag"
    )
}

/// Reads the forms of the table "Pay and owe". Every word about paying has to be a part of the form.
fn way(words: &[&str]) -> Way {
    let words: Vec<&str> = words.iter().copied().filter(|word| !is_small(word)).collect();
    let payments = words.iter().filter(|word| is_about_paying(word)).count();
    if payments == 0 {
        let has_taken = matches!(
            words.as_slice(),
            [.., "i" | "we", "took"] | [.., "kinuha", "ko" | "namin"]
        );
        return if has_taken {
            Way::Said(Hint::WentOut)
        } else {
            Way::NotSaid
        };
    }
    let first = words.iter().position(|word| is_about_paying(word)).unwrap_or_default();
    let found = (first.saturating_sub(3)..=first).find_map(|start| form(&words[..start], &words[start..]));
    match found {
        Some(hint) if !words.iter().any(|word| is_doubt(word)) && payments == 1 + debts_that_are_paid(hint, &words) => {
            Way::Said(hint)
        }
        Some(_) | None => Way::Unclear,
    }
}

/// "Ang utang niya" after a payment is what was paid. A debt with a name can be the debt of another person.
fn debts_that_are_paid(hint: Hint, words: &[&str]) -> usize {
    let is_payment = matches!(hint, Hint::CameToUs | Hint::WentOut)
        && words
            .iter()
            .any(|word| word.contains("ayar") || word.contains("ayad") || *word == "paid");
    let debt = words.iter().position(|word| *word == "utang").filter(|debt| *debt > 0);
    let is_plain = debt.is_some_and(|debt| {
        matches!(words[debt - 1], "ang" | "ng" | "sa")
            && !matches!(words.get(debt + 1), Some(&("ni" | "nina" | "kay" | "ng" | "sa")))
    });
    usize::from(is_payment && is_plain)
}

fn form(before: &[&str], from_here: &[&str]) -> Option<Hint> {
    let is_us = |word: &&str| matches!(*word, "i" | "we" | "ako" | "kami");
    let is_by_us = before.last().is_some_and(is_us);
    let owed = |is_by_us: bool| Some(if is_by_us { Hint::WeOwe } else { Hint::StillOwed });
    let owed_by_somebody = || if before.is_empty() { None } else { owed(is_by_us) };
    match from_here {
        ["hindi" | "di", "nagbayad", rest @ ..] => owed(rest.first().is_some_and(is_us)),
        ["hindi" | "di", "ako" | "kami", "nagbayad", ..] => Some(Hint::WeOwe),
        ["hindi" | "di", "ako" | "kami", "binayaran", ..] => Some(Hint::StillOwed),
        ["did", "not", "pay", ..]
        | ["didn't", "pay", ..]
        | ["has" | "have", "not", "paid", ..]
        | ["hasn't" | "haven't", "paid", ..]
        | ["will", "pay", ..] => owed_by_somebody(),
        ["magbabayad", rest @ ..] if !is_negated(before) => owed(rest.first().is_some_and(is_us)),
        ["wala", "bayad" | "pang", ..] | ["walang", "bayad", ..] => {
            matches!(from_here, [_, "bayad", ..] | [_, "pang", "bayad", ..]).then_some(Hint::StillOwed)
        }
        ["unpaid", ..] => Some(Hint::StillOwed),
        _ if is_negated(before) => None,
        ["nagbayad", "si" | "sina" | "ang" | "siya" | "sila", ..] => Some(Hint::CameToUs),
        ["nagbayad", "ako" | "kami", ..] => Some(Hint::WentOut),
        ["binayaran", "ako" | "kami", "ni" | "nina" | "ng", ..] => Some(Hint::CameToUs),
        ["binayaran", "ng" | "ni" | "nina" | "niya" | "nila", rest @ ..] => {
            let is_a_debt = rest.windows(2).any(|pair| pair == ["ang", "utang"]);
            is_a_debt.then_some(Hint::CameToUs)
        }
        ["binayaran", "ko" | "namin", "si" | "sina" | "ang", ..] => Some(Hint::WentOut),
        ["bayad", "ni" | "nina", ..] => Some(Hint::CameToUs),
        ["i" | "we", "paid", ..] => Some(Hint::WentOut),
        ["i", "was", "paid", rest @ ..] | ["we", "were", "paid", rest @ ..] => {
            (payer(rest) == Some(Payer::Somebody)).then_some(Hint::CameToUs)
        }
        ["was" | "were", "paid", rest @ ..] => {
            let is_somebody = before.last().is_some_and(|word| !is_us(word));
            (is_somebody && payer(rest) != Some(Payer::Somebody)).then_some(Hint::WentOut)
        }
        ["paid", "me" | "us", ..] => (!before.is_empty() && !is_by_us).then_some(Hint::CameToUs),
        ["may", "utang", "si" | "sina", _, ..] | ["utang", "ni" | "nina", _, ..] => Some(Hint::StillOwed),
        ["utang", "ko" | "namin", "kay" | "sa", ..] | ["i" | "we", "owe", ..] => Some(Hint::WeOwe),
        ["owes", ..] => (!before.is_empty()).then_some(Hint::StillOwed),
        _ => None,
    }
}

fn is_negated(before: &[&str]) -> bool {
    before
        .iter()
        .any(|word| is_no(word) || matches!(*word, "wala" | "walang") || word.ends_with("n't"))
}

#[derive(Debug, PartialEq)]
enum Payer {
    Somebody,
    /// "By GCash": a place of money pays nobody. "By me" is no other person.
    NobodyElse,
}

fn payer(words: &[&str]) -> Option<Payer> {
    let by = words.iter().position(|word| *word == "by")?;
    let name = match &words[by + 1..] {
        ["the" | "a", name, ..] | [name, ..] => *name,
        [] => return None,
    };
    let is_nobody_else = is_a_place(name) || matches!(name, "me" | "us");
    Some(if is_nobody_else {
        Payer::NobodyElse
    } else {
        Payer::Somebody
    })
}

/// A place for money, or a way to pay.
fn is_a_place(word: &str) -> bool {
    matches!(
        word,
        "gcash" | "maya" | "paymaya" | "bank" | "cash" | "card" | "check" | "cheque" | "transfer" | "online"
    )
}
