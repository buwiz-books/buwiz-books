//! Finds the people, the places of money and the words for costs that a sentence says, by the table "Who and what the
//! sentence names" in docs/plans/blueprint/steps/step-1.md. Only what it finds goes to the AI, in the words of the sentence.

use std::iter;
use std::ops::Range;

use super::forms::{can_mean_a_place, common_place, length_of_a_name};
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

/// Where the sentence names somebody or a place. The same words can name both. A place that is said and is none of this
/// shop has no ID.
#[derive(Debug, Clone, PartialEq)]
pub struct Mention<Id> {
    /// The bytes of the sentence.
    pub at: Range<usize>,
    pub people: Vec<Id>,
    pub places: Vec<Id>,
}

impl<Id> Mention<Id> {
    pub fn is_place(&self) -> bool {
        !self.places.is_empty() || self.people.is_empty()
    }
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
type Listed<Key> = Vec<(Key, Vec<Spelled>)>;

/// How many pieces a name has, and whom it fits.
type Fits<Id> = Option<(usize, Vec<Id>)>;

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
        let people = spoken(&heard, |rest| people_called(&listed_people, rest));
        let places = spoken(&heard, |rest| self.places_called(&listed_places, rest));
        let mut mentions = mentions(&people, &places);
        mentions.extend(self.places_to_ask(&heard, &listed_places, &mentions));
        mentions.sort_by_key(|mention| mention.at.start);
        Found {
            mentions,
            people: once(people.into_iter().map(|(_, person)| person)),
            places: self.listed(places),
            costs: self.costs_in(&heard),
        }
    }

    /// Everybody in the business with this name, by the same rule as for a name in the sentence.
    pub fn person(&self, name: &str) -> Vec<Id> {
        let name = spelled(name);
        let fits = people_called(&self.listed_people(), &name);
        fits.filter(|(length, _)| *length == name.len())
            .map_or_else(Vec::new, |(_, ids)| ids)
    }

    /// The words for a place that are no whole name of one: "BPI" when the shop has BPI Savings, and "Maya" when it has no
    /// Maya.
    ///
    /// Decided: such a word is a place that the card asks about, and not a line of the short lists, because the drawer in
    /// its place would be wrong without a sign of it. "Cash" means the drawer of the shop, also when another place has the
    /// word in its name. The price is a question when the word meant something else.
    fn places_to_ask(&self, heard: &Heard, places: &Listed<Id>, named: &[Mention<Id>]) -> Vec<Mention<Id>> {
        let is_named = |at: &Range<usize>| named.iter().any(|one| one.at.start <= at.start && at.end <= one.at.end);
        let asked = heard.pieces.iter().filter_map(|piece| {
            let word = piece.token.as_deref()?;
            let has_it = |name: &[Spelled]| name.iter().any(|part| part.key == word);
            let having = places.iter().filter(|(_, name)| has_it(name));
            let places: Vec<Id> = having.map(|(id, _)| *id).collect();
            let is_place = is_word_of_a_place(word) || (!places.is_empty() && can_mean_a_place(word));
            (is_place && !is_named(&piece.at)).then(|| Mention {
                at: piece.at.clone(),
                people: Vec::new(),
                places,
            })
        });
        asked.collect()
    }

    fn listed_people(&self) -> Listed<Id> {
        let people = self.people.iter();
        people.map(|(id, name)| (*id, spelled(name))).collect()
    }

    /// The drawer and the box at home have only the words that everybody has for them.
    fn listed_places(&self) -> Listed<Id> {
        let has_a_name = |place: &&Place<Id>| match place.sort {
            PlaceSort::Drawer | PlaceSort::Box => false,
            PlaceSort::Wallet | PlaceSort::Bank | PlaceSort::Card | PlaceSort::Other => true,
        };
        let places = self.places.iter().filter(has_a_name);
        places.map(|place| (place.id, spelled(&place.name))).collect()
    }

    pub(super) fn sort_of(&self, id: Id) -> Option<PlaceSort> {
        self.places.iter().find(|place| place.id == id).map(|place| place.sort)
    }

    fn places_called(&self, places: &Listed<Id>, rest: &[Spelled]) -> Fits<Id> {
        longest(places, rest).or_else(|| {
            let word = rest.first()?.token.as_deref()?;
            let ids = self.places_by_a_common_word(word);
            let length = rest.iter().position(|piece| piece.is_end)? + 1;
            (!ids.is_empty()).then_some((length, ids))
        })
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
                    && spelled(&place.name)
                        .iter()
                        .any(|piece| piece.token.as_deref().and_then(common_place) == Some(wallet))
            })),
            (word, None) if is_word_of_a_place(word) => of(PlaceSort::Box),
            (_, None) => Vec::new(),
        }
    }

    fn costs_in(&self, heard: &Heard) -> Vec<String> {
        let costs = self.costs.iter().enumerate();
        let costs: Listed<usize> = costs.map(|(at, cost)| (at, spelled(cost))).collect();
        let found = spoken(heard, |rest| {
            longest(&costs, rest).map(|(length, all)| (length, vec![all[0]]))
        });
        once(found.into_iter().map(|(_, cost)| cost))
            .into_iter()
            .map(|spoken| spoken.words)
            .collect()
    }
}

/// The words that name a place of money for everybody: those of `common_place`, and the ones for the box at home.
fn is_word_of_a_place(word: &str) -> bool {
    common_place(word).is_some() || matches!(word, "box" | "bahay" | "home")
}

fn ids<'a, Id: Copy + 'a>(places: impl Iterator<Item = &'a Place<Id>>) -> Vec<Id> {
    places.map(|place| place.id).collect()
}

/// Everybody and everything whose whole name these pieces begin with. The longest name counts.
fn longest<Id: Copy>(listed: &Listed<Id>, rest: &[Spelled]) -> Fits<Id> {
    let fitting = listed
        .iter()
        .filter_map(|(id, name)| Some((length_of_a_name(name, rest)?, *id)));
    let fitting: Vec<(usize, Id)> = fitting.collect();
    let most = fitting.iter().map(|(length, _)| *length).max()?;
    let ids = fitting.iter().filter(|(length, _)| *length == most);
    Some((most, ids.map(|(_, id)| *id).collect()))
}

/// A title counts only for who is listed with this very one.
fn people_called<Id: Copy>(people: &Listed<Id>, rest: &[Spelled]) -> Fits<Id> {
    let exact = longest(people, rest);
    let titles = length_of_titles(rest);
    let without_titles: Listed<Id> = people
        .iter()
        .map(|(id, name)| (*id, name[length_of_titles(name)..].to_vec()))
        .collect();
    let other = longest(&without_titles, &rest[titles..]).map(|(length, ids)| (titles + length, ids));
    match (exact, other) {
        (Some(exact), Some(other)) if other.0 > exact.0 => Some(other),
        (Some(exact), _) => Some(exact),
        (None, other) => other,
    }
}

/// The titles before a name, each with its point.
fn length_of_titles(name: &[Spelled]) -> usize {
    let mut length = 0;
    while name.get(length).is_some_and(|piece| piece.is_a_title) {
        length += name[length..].iter().take_while(|piece| !piece.is_end).count() + 1;
        length += usize::from(name.get(length).is_some_and(|piece| piece.key == "."));
    }
    length
}

/// The names of a list in the order of the sentence, and where each stands.
fn spoken<Id>(heard: &Heard, called: impl Fn(&[Spelled]) -> Fits<Id>) -> Vec<(Range<usize>, Spoken<Id>)> {
    let mut found = Vec::new();
    let mut at = 0;
    while at < heard.pieces.len() {
        let Some((length, ids)) = called(&heard.pieces[at..]) else {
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
