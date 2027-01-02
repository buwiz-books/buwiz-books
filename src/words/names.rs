//! Finds the people, the places of money and the words for costs that a sentence says, by the table "Who and what the
//! sentence names" in docs/plans/blueprint/steps/step-1.md. Only what it finds goes to the AI, in the words of the sentence.

use std::iter;
use std::ops::Range;

use super::forms::{common_place, is_title, words_of_a_name};
use super::numbers::{Spelled, spelled};
use super::slip::Lists;
use crate::actions::day_sum::DRAWER;

/// What the short list calls the box at home.
pub const BOX_AT_HOME: &str = "box_at_home";

/// What a place of money is, for the words that name it everywhere.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaceSort {
    Drawer,
    Box,
    Wallet,
    Bank,
    Card,
    Other,
}

#[derive(Debug, Clone)]
pub struct Place<Id> {
    pub id: Id,
    pub name: String,
    pub sort: PlaceSort,
}

/// Everything that the sentences of one shop can name.
#[derive(Debug, Clone)]
pub struct Names<Id> {
    pub people: Vec<(Id, String)>,
    pub places: Vec<Place<Id>>,
    /// The words that this business uses for its costs.
    pub costs: Vec<String>,
}

/// A name as the sentence says it, and everybody whom it fits. With two IDs nobody knows yet which one is meant.
#[derive(Debug, Clone, PartialEq)]
pub struct Spoken<Id> {
    pub words: String,
    pub ids: Vec<Id>,
}

/// A place in the sentence where a name of a list stands. The same words can name a person and a place.
#[derive(Debug, Clone, PartialEq)]
pub struct Mention<Id> {
    /// The bytes of the sentence.
    pub at: Range<usize>,
    pub people: Vec<Id>,
    pub places: Vec<Id>,
}

/// What a sentence names, each once.
#[derive(Debug, Clone, PartialEq)]
pub struct Found<Id> {
    pub people: Vec<Spoken<Id>>,
    pub places: Vec<Spoken<Id>>,
    pub costs: Vec<String>,
    /// Every time that it names a person or a place, in the order of the sentence.
    pub mentions: Vec<Mention<Id>>,
}

impl<Id> Found<Id> {
    /// The short lists for the cut, the AI and the check. The door chooses the account of a cost, so there is none.
    pub fn lists(&self) -> Lists {
        let words = |spoken: &[Spoken<Id>]| spoken.iter().map(|spoken| spoken.words.clone()).collect();
        Lists {
            accounts: Vec::new(),
            people: words(&self.people),
            places: words(&self.places),
        }
    }

    /// Everybody whom this line of the short list of people can mean.
    pub fn person(&self, words: &str) -> &[Id] {
        ids_of(&self.people, words)
    }

    /// Every place that this line of the short list of places can mean.
    pub fn place(&self, words: &str) -> &[Id] {
        ids_of(&self.places, words)
    }
}

fn ids_of<'a, Id>(spoken: &'a [Spoken<Id>], words: &str) -> &'a [Id] {
    let found = spoken.iter().find(|spoken| spoken.words == words);
    found.map_or(&[], |found| &found.ids)
}

/// A sentence in the pieces of the one cut.
struct Heard<'a> {
    sentence: &'a str,
    pieces: Vec<Spelled>,
}

/// The names of a list, each in the pieces of the same cut.
type Listed<Key> = Vec<(Key, Vec<String>)>;

impl<Id: Copy + PartialEq> Names<Id> {
    /// What the sentence names.
    ///
    /// Decided: a name counts only when all its words stand together in the sentence, with ñ and without a guess. A title
    /// such as "Aling" can be more or less. The price is that "Dodong" does not find Dodong Cruz: the card says "New
    /// person: Dodong", and the person picks the right one.
    pub fn find(&self, sentence: &str) -> Found<Id> {
        let heard = Heard {
            sentence,
            pieces: spelled(sentence),
        };
        let (listed_people, listed_places) = (self.listed_people(), self.listed_places());
        let people = spoken(&heard, |run| people_called(&listed_people, run));
        let places = spoken(&heard, |run| self.places_called(&listed_places, run));
        Found {
            mentions: mentions(&people, &places),
            people: once(people.into_iter().map(|(_, person)| person)),
            places: self.listed(places),
            costs: self.costs_in(&heard),
        }
    }

    /// Everybody in the business with this name, by the same rule as for a name in the sentence.
    pub fn person(&self, name: &str) -> Vec<Id> {
        people_called(&self.listed_people(), &words_of_a_name(name))
    }

    fn listed_people(&self) -> Listed<Id> {
        let people = self.people.iter();
        people.map(|(id, name)| (*id, words_of_a_name(name))).collect()
    }

    /// The drawer and the box at home have only the words that everybody has for them.
    fn listed_places(&self) -> Listed<Id> {
        let has_a_name = |place: &&Place<Id>| match place.sort {
            PlaceSort::Drawer | PlaceSort::Box => false,
            PlaceSort::Wallet | PlaceSort::Bank | PlaceSort::Card | PlaceSort::Other => true,
        };
        let places = self.places.iter().filter(has_a_name);
        places.map(|place| (place.id, words_of_a_name(&place.name))).collect()
    }

    pub(super) fn sort_of(&self, id: Id) -> Option<PlaceSort> {
        self.places.iter().find(|place| place.id == id).map(|place| place.sort)
    }

    fn places_called(&self, places: &Listed<Id>, run: &[String]) -> Vec<Id> {
        let called = places.iter().filter(|(_, name)| name == run);
        let named: Vec<Id> = called.map(|(id, _)| *id).collect();
        match run {
            [word] if named.is_empty() => self.places_by_a_common_word(word),
            _ => named,
        }
    }

    /// The short list of these places, where the drawer and the box at home have a name of their own.
    fn listed(&self, places: Vec<(Range<usize>, Spoken<Id>)>) -> Vec<Spoken<Id>> {
        let listed = places.into_iter().map(|(_, spoken)| {
            let sort = match spoken.ids.as_slice() {
                [id] => self.sort_of(*id),
                _ => None,
            };
            let words = match sort {
                Some(PlaceSort::Drawer) => DRAWER.to_owned(),
                Some(PlaceSort::Box) => BOX_AT_HOME.to_owned(),
                Some(PlaceSort::Wallet | PlaceSort::Bank | PlaceSort::Card | PlaceSort::Other) | None => spoken.words,
            };
            Spoken { words, ids: spoken.ids }
        });
        once(listed)
    }

    fn places_by_a_common_word(&self, word: &str) -> Vec<Id> {
        let of = |sort: PlaceSort| ids(self.places.iter().filter(|place| place.sort == sort));
        match (word, common_place(word)) {
            (_, Some("drawer" | "cash")) => of(PlaceSort::Drawer),
            (_, Some("bank")) => of(PlaceSort::Bank),
            (_, Some("card")) => of(PlaceSort::Card),
            (_, Some(wallet)) => ids(self.places.iter().filter(|place| {
                place.sort == PlaceSort::Wallet
                    && words_of_a_name(&place.name)
                        .iter()
                        .any(|word| common_place(word) == Some(wallet))
            })),
            ("box" | "bahay" | "home", None) => of(PlaceSort::Box),
            (_, None) => Vec::new(),
        }
    }

    fn costs_in(&self, heard: &Heard) -> Vec<String> {
        let costs: Vec<Vec<String>> = self.costs.iter().map(|cost| words_of_a_name(cost)).collect();
        let found = spoken(heard, |run| {
            costs
                .iter()
                .position(|cost| cost == run)
                .into_iter()
                .collect::<Vec<_>>()
        });
        once(found.into_iter().map(|(_, cost)| cost))
            .into_iter()
            .map(|spoken| spoken.words)
            .collect()
    }
}

fn ids<'a, Id: Copy + 'a>(places: impl Iterator<Item = &'a Place<Id>>) -> Vec<Id> {
    places.map(|place| place.id).collect()
}

fn people_called<Id: Copy>(people: &Listed<Id>, run: &[String]) -> Vec<Id> {
    let with = |fits: &dyn Fn(&[String]) -> bool| -> Vec<Id> {
        let fitting = people.iter().filter(|(_, name)| fits(name));
        fitting.map(|(id, _)| *id).collect()
    };
    let exact = with(&|name| name == run);
    let rest = without_titles(run);
    if !exact.is_empty() || rest.is_empty() {
        return exact;
    }
    with(&|name| without_titles(name) == rest)
}

fn without_titles(words: &[String]) -> Vec<&String> {
    words.iter().filter(|word| !is_title(word)).collect()
}

/// More words and signs than any name has.
const MOST_PIECES: usize = 12;

/// The names of a list in the order of the sentence, and where each stands. Where a longer and a shorter name begin, the
/// longer one counts.
fn spoken<Id>(heard: &Heard, ids_of: impl Fn(&[String]) -> Vec<Id>) -> Vec<(Range<usize>, Spoken<Id>)> {
    let keys: Vec<String> = heard.pieces.iter().map(|piece| piece.key.clone()).collect();
    let mut found = Vec::new();
    let mut at = 0;
    while at < keys.len() {
        let rest = &keys[at..];
        let longest = (1..=rest.len().min(MOST_PIECES)).rev().find_map(|length| {
            let ids = ids_of(&rest[..length]);
            (!ids.is_empty()).then_some((length, ids))
        });
        let Some((length, ids)) = longest else {
            at += 1;
            continue;
        };
        let name = &heard.pieces[at..at + length];
        let mut words = String::new();
        for (before, piece) in iter::once(None).chain(name.iter().map(Some)).zip(name) {
            let has_a_gap = before.is_some_and(|before| before.at.end < piece.at.start);
            words.extend(has_a_gap.then_some(' '));
            words.push_str(&heard.sentence[piece.at.clone()]);
        }
        found.push((name[0].at.start..name[length - 1].at.end, Spoken { words, ids }));
        at += length;
    }
    found
}

/// Where the sentence names somebody or something. In "GCash of Tess" the name of Tess is a part of the place.
fn mentions<Id: Copy>(
    people: &[(Range<usize>, Spoken<Id>)],
    places: &[(Range<usize>, Spoken<Id>)],
) -> Vec<Mention<Id>> {
    let ids_at = |names: &[(Range<usize>, Spoken<Id>)], at: &Range<usize>| -> Vec<Id> {
        let same = names.iter().filter(|(other, _)| other == at);
        same.flat_map(|(_, spoken)| spoken.ids.iter().copied()).collect()
    };
    let mut all: Vec<Range<usize>> = people.iter().chain(places).map(|(at, _)| at.clone()).collect();
    all.sort_by_key(|at| (at.start, at.end));
    all.dedup();
    let is_part = |at: &Range<usize>| {
        let mut others = all.iter().filter(|other| *other != at);
        others.any(|other| other.start <= at.start && at.end <= other.end)
    };
    let whole = all.iter().filter(|at| !is_part(at));
    whole
        .map(|at| Mention {
            at: at.clone(),
            people: ids_at(people, at),
            places: ids_at(places, at),
        })
        .collect()
}

/// Decided: the same people or places are one line of a short list, also when the sentence says them twice in other words,
/// so that the check sees two numbers for one blank. The price is that the AI gets only the first spelling.
fn once<Id: PartialEq>(spoken: impl Iterator<Item = Spoken<Id>>) -> Vec<Spoken<Id>> {
    let mut all: Vec<Spoken<Id>> = Vec::new();
    for one in spoken {
        if all.iter().all(|other| other.ids != one.ids) {
            all.push(one);
        }
    }
    all
}
