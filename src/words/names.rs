//! Finds the people, the places of money and the words for costs that a sentence says, by the table "Who and what the
//! sentence names" in docs/plans/blueprint/steps/step-1.md. Only what it finds goes to the AI, in the words of the sentence.

use super::forms::{common_place, is_title, words_of_a_name};
use super::numbers::plain_key;
use super::slip::Lists;
use crate::actions::day_sum::DRAWER;
use crate::actions::kinds::is_unseen;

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

/// What a sentence names, each once.
#[derive(Debug, Clone, PartialEq)]
pub struct Found<Id> {
    pub people: Vec<Spoken<Id>>,
    pub places: Vec<Spoken<Id>>,
    pub costs: Vec<String>,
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

struct Word<'a> {
    typed: &'a str,
    key: String,
    /// Whether a mark after it ends a name.
    ends: bool,
}

impl<Id: Copy + PartialEq> Names<Id> {
    /// What the sentence names.
    ///
    /// Decided: a name counts only when all its words stand together in the sentence, with ñ and without a guess. A title
    /// such as "Aling" can be more or less. The price is that "Dodong" does not find Dodong Cruz: the card says "New
    /// person: Dodong", and the person picks the right one.
    pub fn find(&self, sentence: &str) -> Found<Id> {
        let words = words(sentence);
        Found {
            people: spoken(&words, |run| self.people_called(run)),
            places: self.places_in(&words),
            costs: self.costs_in(&words),
        }
    }

    /// Everybody in the business with this name, by the same rule as for a name in the sentence.
    pub fn person(&self, name: &str) -> Vec<Id> {
        self.people_called(&words_of_a_name(name))
    }

    fn people_called(&self, run: &[String]) -> Vec<Id> {
        let with = |fits: &dyn Fn(&[String]) -> bool| -> Vec<Id> {
            let people = self.people.iter().filter(|(_, name)| fits(&words_of_a_name(name)));
            people.map(|(id, _)| *id).collect()
        };
        let exact = with(&|name| name == run);
        let rest = without_titles(run);
        if !exact.is_empty() || rest.is_empty() {
            return exact;
        }
        with(&|name| without_titles(name) == rest)
    }

    fn places_in(&self, words: &[Word]) -> Vec<Spoken<Id>> {
        let named = spoken(words, |run| {
            let called = |place: &&Place<Id>| match place.sort {
                PlaceSort::Drawer | PlaceSort::Box => false,
                PlaceSort::Wallet | PlaceSort::Bank | PlaceSort::Card | PlaceSort::Other => {
                    words_of_a_name(&place.name) == run
                }
            };
            let named = ids(self.places.iter().filter(called));
            match run {
                [word] if named.is_empty() => self.places_by_a_common_word(word),
                _ => named,
            }
        });
        let listed = named.into_iter().map(|spoken| {
            let sort = self.places.iter().find(|place| spoken.ids == [place.id]);
            let words = match sort.map(|place| place.sort) {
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

    fn costs_in(&self, words: &[Word]) -> Vec<String> {
        let found = spoken(words, |run| {
            let is_one = |(_, cost): &(usize, &String)| words_of_a_name(cost) == run;
            let costs = self.costs.iter().enumerate().filter(is_one);
            costs.map(|(at, _)| at).take(1).collect()
        });
        found.into_iter().map(|spoken| spoken.words).collect()
    }
}

fn ids<'a, Id: Copy + 'a>(places: impl Iterator<Item = &'a Place<Id>>) -> Vec<Id> {
    places.map(|place| place.id).collect()
}

fn without_titles(words: &[String]) -> Vec<&String> {
    words.iter().filter(|word| !is_title(word)).collect()
}

/// Longer than any name.
const MOST_WORDS: usize = 8;

/// The names of a list in the order of the sentence. Where a longer and a shorter name begin, the longer one counts.
fn spoken<Id: PartialEq>(words: &[Word], ids_of: impl Fn(&[String]) -> Vec<Id>) -> Vec<Spoken<Id>> {
    let mut found = Vec::new();
    let mut at = 0;
    while at < words.len() {
        let rest = &words[at..];
        let together = rest.iter().position(|word| word.ends).map_or(rest.len(), |end| end + 1);
        let longest = (1..=together.min(MOST_WORDS)).rev().find_map(|length| {
            let keys: Vec<String> = rest[..length].iter().map(|word| word.key.clone()).collect();
            Some((length, ids_of(&keys))).filter(|(_, ids)| !ids.is_empty())
        });
        let Some((length, ids)) = longest else {
            at += 1;
            continue;
        };
        let typed: Vec<&str> = rest[..length].iter().map(|word| word.typed).collect();
        found.push(Spoken {
            words: typed.join(" "),
            ids,
        });
        at += length;
    }
    once(found.into_iter())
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

fn words(text: &str) -> Vec<Word<'_>> {
    let is_in_a_word = |sign: char| {
        sign.is_alphanumeric()
            || unicode_normalization::char::is_combining_mark(sign)
            || is_unseen(sign)
            || matches!(sign, '\'' | '-' | '\u{2010}'..='\u{2013}' | '\u{2018}'..='\u{201B}')
    };
    let mut words: Vec<Word> = Vec::new();
    let mut rest = text;
    loop {
        let gap = rest.find(is_in_a_word).unwrap_or(rest.len());
        if let Some(before) = words.last_mut() {
            // The point after "Mr." and "Ma." ends no name.
            let is_short = before.key.chars().count() <= 2 || is_title(&before.key);
            before.ends = rest[..gap].contains(|sign| match sign {
                '.' => !is_short,
                _ => !sign.is_whitespace() && sign != '_',
            });
        }
        rest = &rest[gap..];
        if rest.is_empty() {
            return words;
        }
        let end = rest.find(|sign| !is_in_a_word(sign)).unwrap_or(rest.len());
        let typed = rest[..end].trim_matches(['-', '\'', '\u{2018}', '\u{2019}']);
        rest = &rest[end..];
        let key = plain_key(typed);
        if !key.is_empty() {
            words.push(Word {
                typed,
                key,
                ends: false,
            });
        }
    }
}
