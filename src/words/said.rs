//! What a sentence says about each of its amounts: whether it is taken back, which way the money went, which place is named,
//! and whether a signal leaves it open. A clause with a signal is in a form of `FORMS` from end to end, or it is asked.

use super::forms::{Hint, Item, Known, Match, Place, Says, common_place, matching, named, words_of_a_name};
use super::is_money_word;
use super::numbers::{Cut, End, PieceKind, Reading};
use super::signals::{
    changes_the_number, each_sign, each_word, is_about_paying, is_arrow, is_arrow_to_the_right, is_correcting,
    is_doubt, is_no, is_order, is_other_money, is_other_money_code, is_other_money_sign,
};
use super::slip::{Lists, Question};

#[derive(Debug, Clone, Default)]
pub(super) struct Said {
    pub is_taken_back: bool,
    pub way: Option<Hint>,
    /// A signal in no form.
    pub asks: Option<Question>,
    /// The places for money and the people that are named with it.
    pub places: Vec<Place>,
    pub people: Vec<Vec<String>>,
}

/// The pieces between two ends.
struct Clause<'a> {
    items: Vec<Item<'a>>,
    amounts: Vec<usize>,
    asks: Option<Question>,
    places: Vec<Place>,
    people: Vec<Vec<String>>,
}

/// What is said about each piece of the cut. Only an amount can have something.
pub(super) fn said(cut: &Cut, lists: &Lists) -> Vec<Said> {
    let words_of = |names: &[String]| names.iter().map(|name| words_of_a_name(name)).collect();
    let known = Known {
        people: words_of(&lists.people),
        places: lists.places.iter().map(|name| words_of_a_place(name)).collect(),
    };
    let sentences = sentences(cut, &known);
    let mut said = vec![Said::default(); cut.pieces.len()];
    name_places_and_people(&sentences, &mut said);
    for (position, sentence) in sentences.iter().enumerate() {
        read_sentence(sentence, &known, position + 1 == sentences.len(), &mut said);
    }
    ask_around_sentences_without_a_number(&sentences, &known, &mut said);
    said
}

fn words_of_a_place(name: &str) -> Vec<String> {
    let words = words_of_a_name(name).into_iter();
    words
        .map(|word| common_place(&word).map_or(word, String::from))
        .collect()
}

fn sentences<'a>(cut: &'a Cut, known: &Known) -> Vec<Vec<Clause<'a>>> {
    let mut sentences = vec![Vec::new()];
    let mut start = 0;
    for end in 0..=cut.pieces.len() {
        let kind = cut.ends.get(end).copied().unwrap_or(End::Sentence);
        if kind == End::No {
            continue;
        }
        if start < end {
            let clauses = sentences.last_mut().expect("the sentence that is open");
            clauses.push(Clause::of(cut, start..end, known));
        }
        if kind == End::Sentence && sentences.last().is_some_and(|clauses| !clauses.is_empty()) {
            sentences.push(Vec::new());
        }
        start = end + 1;
    }
    sentences.retain(|clauses| !clauses.is_empty());
    sentences
}

impl<'a> Clause<'a> {
    fn of(cut: &'a Cut, range: std::ops::Range<usize>, known: &Known) -> Self {
        let mut clause = Self {
            items: Vec::new(),
            amounts: Vec::new(),
            asks: None,
            places: Vec::new(),
            people: Vec::new(),
        };
        for position in range.clone() {
            let has_an_amount = !clause.amounts.is_empty();
            let signal = signal_at(cut, position, position == range.start || has_an_amount);
            // A word about paying says best what to ask.
            if clause.asks.is_none() || signal == Some(Question::WhichWay) {
                clause.asks = signal.or(clause.asks);
            }
            clause.items.extend(item_at(cut, position, signal.is_some()));
            if is_amount(&cut.pieces[position].kind) {
                clause.amounts.push(position);
            }
        }
        (clause.places, clause.people) = named(&clause.items, known);
        clause
    }
}

fn is_amount(piece: &PieceKind) -> bool {
    match piece {
        PieceKind::Number(number) => match number.reading {
            Reading::One(_) | Reading::Choose(_) | Reading::Apart { .. } | Reading::Ask(_) => true,
            Reading::NotMoney(_) | Reading::Weak(_) => false,
        },
        PieceKind::Word(_) | PieceKind::Mark(_) => false,
    }
}

fn item_at(cut: &Cut, position: usize, is_signal: bool) -> Option<Item<'_>> {
    match &cut.pieces[position].kind {
        PieceKind::Word(word) if is_money_word(&word.key) => None,
        PieceKind::Word(word) => Some(Item::Word {
            key: &word.key,
            typed: &word.text,
            is_signal,
        }),
        kind @ PieceKind::Number(_) if is_amount(kind) => Some(Item::Number(position)),
        PieceKind::Number(_) => Some(Item::Other),
        // A point that ends nothing belongs to a word, as in "Mr. Cruz".
        PieceKind::Mark('₱' | '.') => None,
        // "->" and "=>" are an arrow with their last sign.
        PieceKind::Mark('-' | '=' | '—') if matches!(mark_at(cut, position + 1), Some('-' | '=' | '—' | '>')) => {
            None
        }
        PieceKind::Mark('>')
            if matches!(
                position.checked_sub(1).and_then(|at| mark_at(cut, at)),
                Some('-' | '=' | '—')
            ) =>
        {
            Some(Item::Arrow)
        }
        PieceKind::Mark(sign) if is_arrow_to_the_right(*sign) => Some(Item::Arrow),
        PieceKind::Mark(_) => Some(Item::Other),
    }
}

fn mark_at(cut: &Cut, position: usize) -> Option<char> {
    match cut.pieces.get(position)?.kind {
        PieceKind::Mark(sign) => Some(sign),
        PieceKind::Word(_) | PieceKind::Number(_) => None,
    }
}

/// What a signal at this piece makes our code ask. "Ay" is one at the start of a clause and after an amount; between a
/// label and its amount it is grammar.
fn signal_at(cut: &Cut, position: usize, can_correct: bool) -> Option<Question> {
    match &cut.pieces[position].kind {
        PieceKind::Mark(sign) if is_arrow(*sign) => Some(Question::WasItCorrected),
        PieceKind::Mark(sign) => {
            (each_sign(*sign).is_some() || is_other_money_sign(*sign)).then_some(Question::WhichAmount)
        }
        PieceKind::Number(number) => {
            let is_for_each =
                matches!(number.reading, Reading::Weak(_)) && number.text.to_lowercase().starts_with("tig");
            is_for_each.then_some(Question::WhichAmount)
        }
        PieceKind::Word(word) => {
            let key = word.key.as_str();
            let is_in_a_time = key == "m" && position.checked_sub(1).and_then(|at| mark_at(cut, at)) == Some('.');
            let changes = (changes_the_number(key) && !is_in_a_time)
                || each_word(key).is_some()
                || is_other_money(key)
                || is_other_money_code(&word.text);
            if is_about_paying(key) {
                Some(Question::WhichWay)
            } else if is_correcting(key) || is_no(key) || (key == "ay" && can_correct) {
                Some(Question::WasItCorrected)
            } else if is_order(key) {
                Some(Question::AnOrder)
            } else if is_doubt(key) {
                Some(Question::NotSure)
            } else {
                changes.then_some(Question::WhichAmount)
            }
        }
    }
}

fn read_sentence(clauses: &[Clause], known: &Known, is_last: bool, said: &mut [Said]) {
    let mut asks_all = None;
    let mut start = 0;
    while let Some(clause) = clauses.get(start) {
        // The longest form has three clauses.
        let here = &clauses[start..clauses.len().min(start + 3)];
        let items = here.iter().map(|clause| clause.items.as_slice()).collect::<Vec<_>>();
        let found = matching(&items.join(&Item::Comma), known);
        if let Some(Match {
            says,
            person,
            numbers,
            length,
        }) = found
        {
            let taken = clauses_in(here, length);
            if says != Says::Nothing || (is_last && start + taken == clauses.len()) {
                apply(says, &numbers, said);
                if let Some(person) = person {
                    numbers
                        .iter()
                        .for_each(|number| said[*number].people = vec![person.clone()]);
                }
                start += taken;
                continue;
            }
        }
        if clause.asks.is_some() {
            if clause.amounts.is_empty() {
                asks_all = asks_all.or(clause.asks);
            }
            clause
                .amounts
                .iter()
                .for_each(|amount| said[*amount].asks = clause.asks);
        }
        start += 1;
    }
    if asks_all.is_some() {
        let amounts = clauses.iter().flat_map(|clause| &clause.amounts);
        amounts.for_each(|amount| ask(&mut said[*amount], asks_all));
    }
}

fn clauses_in(clauses: &[Clause], length: usize) -> usize {
    let mut left = length;
    let whole = clauses.iter().take_while(|clause| {
        let is_in_it = left > 0;
        left = left.saturating_sub(clause.items.len() + 1);
        is_in_it
    });
    whole.count()
}

fn apply(says: Says, numbers: &[usize], said: &mut [Said]) {
    match (says, numbers) {
        (Says::Way(hint), numbers) => numbers.iter().for_each(|number| said[*number].way = Some(hint)),
        (Says::TakenBack, [back, new @ ..]) => {
            said[*back].is_taken_back = true;
            // The label of the first number is also the label of the new one.
            let Said { places, people, .. } = said[*back].clone();
            for new in new {
                said[*new].places.extend(&places);
                said[*new].people.extend(people.iter().cloned());
            }
        }
        (Says::TakenBack, []) | (Says::Nothing | Says::Count | Says::CountThenAmount, _) => {}
    }
}

/// A name in a clause without an amount can belong to the amount before it and to the one after it, in the same sentence or
/// else in the ones beside it.
fn name_places_and_people(sentences: &[Vec<Clause>], said: &mut [Said]) {
    for (position, sentence) in sentences.iter().enumerate() {
        let (before, after) = (&sentences[..position], &sentences[position + 1..]);
        let has_an_amount = sentence.iter().any(|clause| !clause.amounts.is_empty());
        for (position, clause) in sentence
            .iter()
            .enumerate()
            .filter(|(_, clause)| !clause.places.is_empty() || !clause.people.is_empty())
        {
            let amounts: Vec<usize> = if !clause.amounts.is_empty() {
                clause.amounts.clone()
            } else if has_an_amount {
                amounts_beside(sentence[..position].iter(), sentence[position..].iter())
            } else {
                amounts_beside(before.iter().flatten(), after.iter().flatten())
            };
            for amount in amounts {
                said[amount].places.extend(&clause.places);
                said[amount].people.extend(clause.people.iter().cloned());
            }
        }
    }
}

fn amounts_beside<'a>(
    before: impl DoubleEndedIterator<Item = &'a Clause<'a>>,
    mut after: impl Iterator<Item = &'a Clause<'a>>,
) -> Vec<usize> {
    let last = before.rev().find_map(|clause| clause.amounts.last());
    let first = after.find_map(|clause| clause.amounts.first());
    last.into_iter().chain(first).copied().collect()
}

fn ask(said: &mut Said, why: Option<Question>) {
    said.asks = said.asks.or(why);
    said.is_taken_back = false;
}

/// "Ay mali, sorry po." alone can be about the amount before it or the one after it.
fn ask_around_sentences_without_a_number(sentences: &[Vec<Clause>], known: &Known, said: &mut [Said]) {
    let amounts_of = |sentence: &Vec<Clause>| -> Vec<usize> {
        sentence
            .iter()
            .flat_map(|clause| clause.amounts.iter().copied())
            .collect()
    };
    let (mut last, mut waiting) = (None, None);
    for (position, sentence) in sentences.iter().enumerate() {
        let amounts = amounts_of(sentence);
        if let Some(first) = amounts.first() {
            ask_if(&mut said[*first], waiting.take());
            last = amounts.last().copied();
            continue;
        }
        let asks = sentence.iter().find_map(|clause| clause.asks);
        let is_the_end = position + 1 == sentences.len();
        let is_about_the_day = is_the_end
            && matches!(sentence.as_slice(), [clause] if matching(&clause.items, known).is_some_and(|found| found.says == Says::Nothing));
        if asks.is_none() || is_about_the_day {
            continue;
        }
        if let Some(last) = last {
            ask_if(&mut said[last], asks);
        }
        waiting = waiting.or(asks);
    }
}

fn ask_if(said: &mut Said, why: Option<Question>) {
    if why.is_some() {
        ask(said, why);
    }
}
