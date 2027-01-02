//! Every person and every place that the sentence names is on the card, or the card asks. The answer about a sentence can
//! leave a name out, and nobody would see it beside the number. So our code looks for each name, by the table "A name that
//! no line has" in docs/plans/blueprint/steps/step-1.md.

use std::ops::Range;

use super::card::{Goes, Placed, Who};
use super::names::{Found, Mention, Names, PlaceSort};
use super::numbers::{Cut, End, NotMoney, PieceKind, Reading};
use super::slip::Question;

/// Opens the number of each name that no line has, and gives the name to it.
///
/// Decided: a name belongs to the numbers of its own clause, and without one to the number before and after it. Each time
/// that a name is said needs a line of its own, so "GCash 780. Ice 90 from GCash" can not hide the second one. The price
/// is a question when a name is only mentioned.
pub(super) fn ask_about_lost_names<Id: Copy + PartialEq>(
    cut: &Cut,
    names: &Names<Id>,
    found: &Found<Id>,
    placed: &mut [Placed<Id>],
) {
    let pieces: Vec<usize> = placed.iter().map(|one| piece_of(cut, one)).collect();
    let mut all: Vec<(&Mention<Id>, usize, Vec<usize>)> = Vec::new();
    for mention in &found.mentions {
        let piece = cut.pieces.iter().rposition(|piece| piece.at.start <= mention.at.start);
        let Some(piece) = piece.filter(|piece| !is_a_container(cut, names, mention, *piece)) else {
            continue;
        };
        all.push((mention, piece, numbers_near(cut, piece, &pieces)));
    }
    // A name that can belong to only one number takes that one first.
    all.sort_by_key(|(_, _, near)| near.len());
    let mut taken: Vec<(usize, bool)> = Vec::new();
    for (mention, piece, near) in all {
        let is_place = mention.is_place();
        let (have, have_not): (Vec<usize>, Vec<usize>) =
            near.into_iter().partition(|at| has(&placed[*at], mention, names));
        if let Some(line) = have.into_iter().find(|at| !taken.contains(&(*at, is_place))) {
            taken.push((line, is_place));
            continue;
        }
        let Some(nearest) = have_not.iter().min_by_key(|at| pieces[**at].abs_diff(piece)) else {
            continue;
        };
        if placed[*nearest].goes.is_ok() {
            placed[*nearest].goes = Err(if is_place { Question::WhichPlace } else { Question::Who });
            add(&mut placed[*nearest], mention, names);
        } else {
            // Nobody knows yet which of the numbers that wait it is about.
            let waiting = have_not.iter().filter(|at| placed[**at].goes.is_err()).copied();
            for at in waiting.collect::<Vec<usize>>() {
                add(&mut placed[at], mention, names);
            }
        }
    }
}

fn piece_of<Id>(cut: &Cut, placed: &Placed<Id>) -> usize {
    let is_it = |kind: &PieceKind| matches!(kind, PieceKind::Number(number) if number.name == placed.number);
    let piece = cut.pieces.iter().position(|piece| is_it(&piece.kind));
    piece.expect("the check only names numbers of the sentence")
}

/// The numbers that a name at this piece can belong to: those of its clause, or the one before and the one after it in its
/// sentence, or else in the whole text.
fn numbers_near(cut: &Cut, piece: usize, pieces: &[usize]) -> Vec<usize> {
    let in_clause = around(cut, piece, |end| end != End::No);
    let inside: Vec<usize> = (0..pieces.len())
        .filter(|at| in_clause.contains(&pieces[*at]))
        .collect();
    if !inside.is_empty() {
        return inside;
    }
    let in_sentence = around(cut, piece, |end| end == End::Sentence);
    [in_sentence, 0..cut.pieces.len()]
        .into_iter()
        .map(|range| {
            let before = (0..pieces.len()).rfind(|at| pieces[*at] < piece && range.contains(&pieces[*at]));
            let after = (0..pieces.len()).find(|at| pieces[*at] > piece && range.contains(&pieces[*at]));
            before.into_iter().chain(after).collect::<Vec<usize>>()
        })
        .find(|near| !near.is_empty())
        .unwrap_or_default()
}

/// The pieces around this one, up to where something ends.
fn around(cut: &Cut, piece: usize, ends: impl Fn(End) -> bool) -> Range<usize> {
    let start = cut.ends[..piece]
        .iter()
        .rposition(|end| ends(*end))
        .map_or(0, |end| end + 1);
    let end = cut.ends[piece..].iter().position(|end| ends(*end));
    start..end.map_or(cut.pieces.len(), |end| piece + end + 1)
}

/// In "2 box" it is what is counted, and not the box at home.
fn is_a_container<Id: Copy + PartialEq>(cut: &Cut, names: &Names<Id>, mention: &Mention<Id>, piece: usize) -> bool {
    let mut places = mention.places.iter();
    let is_the_word = matches!(&cut.pieces[piece].kind, PieceKind::Word(word) if word.key == "box");
    let is_box =
        places.all(|id| names.sort_of(*id) == Some(PlaceSort::Box)) && (is_the_word || !mention.places.is_empty());
    let before = piece.checked_sub(1).map(|before| &cut.pieces[before].kind);
    let is_counted = matches!(before, Some(PieceKind::Number(number))
        if matches!(number.reading, Reading::NotMoney(NotMoney::Count) | Reading::Ask(_)));
    mention.people.is_empty() && is_box && is_counted
}

/// Whether the number has this person or this place, on its line or while it waits.
fn has<Id: Copy + PartialEq>(placed: &Placed<Id>, mention: &Mention<Id>, names: &Names<Id>) -> bool {
    let is_place = |id: &Id| mention.places.contains(id);
    let is_drawer = || {
        let mut places = mention.places.iter();
        places.any(|id| names.sort_of(*id) == Some(PlaceSort::Drawer))
    };
    let is_person = |who: &Who<Id>| matches!(who, Who::Known(id) if mention.people.contains(id));
    match &placed.goes {
        Err(_) => placed.known.places.iter().any(is_place) || placed.known.people.iter().any(is_person),
        Ok((_, goes)) => match goes {
            Goes::DrawerNow | Goes::ITook | Goes::StaysForTomorrow => is_drawer(),
            Goes::PaidOut { person, from, .. } => {
                from.as_ref().map_or_else(is_drawer, is_place) || person.as_ref().is_some_and(is_person)
            }
            Goes::OldDebtPaid { person, place } => place.as_ref().map_or_else(is_drawer, is_place) || is_person(person),
            Goes::WalletIn { place } => is_place(place),
            Goes::NotPaid { person } => is_person(person),
            Goes::SaidTotal => false,
            Goes::CostTotal { person, from, .. } => {
                is_place(from) || person.is_some_and(|id| mention.people.contains(&id))
            }
        },
    }
}

/// For a place that the shop does not have, the person picks from all that it has.
fn add<Id: Copy + PartialEq>(placed: &mut Placed<Id>, mention: &Mention<Id>, names: &Names<Id>) {
    let known = &mut placed.known;
    let all: Vec<Id> = names.places.iter().map(|place| place.id).collect();
    let is_of_the_shop = !mention.is_place() || !mention.places.is_empty();
    for id in if is_of_the_shop { &mention.places } else { &all } {
        if !known.places.contains(id) {
            known.places.push(*id);
        }
    }
    for id in &mention.people {
        if !known.people.contains(&Who::Known(*id)) {
            known.people.push(Who::Known(*id));
        }
    }
}
