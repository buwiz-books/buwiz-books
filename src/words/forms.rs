//! The clause forms: the only clauses with a signal that say something sure. The tables in section 12 of
//! docs/plans/blueprint/steps/step-1.md have the same rows.

use super::signals::is_doubt;
use super::{can_name_a_cost, has_a_second_meaning, is_counted, is_measure};
use crate::actions::kinds::name_key;

/// The way of the money.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Hint {
    CameToUs,
    WentOut,
    StillOwed,
}

/// What a form says about its numbers.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Says {
    Way(Hint),
    /// The first number is taken back. A second one takes its place.
    TakenBack,
    /// An order about the whole day, which says nothing about a number.
    Nothing,
    /// The first number counts something and is no amount.
    Count,
    /// The same, when the amount after it is not the smaller number.
    CountThenAmount,
}

/// A form is matched from the first word of a clause to the last one, and a comma goes on to the next clause.
///
/// "(na)" can be left out, and "si/sina" is one of the two. N is a number with or without a money mark. PERSON is a name:
/// a person of the short list, one word, or words that all begin with a capital. LISTED is a person of the short list.
/// LABEL is one word or more, and THING is one word that is no place for
/// money.
///
/// In the forms of a count, COUNT is a number below 100 without a money mark. COUNTED is a thing that is counted and can
/// not name a cost, MEASURE is such as "kilo", and ANY is each word that is counted. TIMES is "@", "*", "x", "times" or
/// "tig", PER is "/", "per", "kada" or "bawat", and TIG-N is such as "tig-400".
///
/// After a form about the way of the money a tail can come: see `tail`.
pub const FORMS: &[(&str, Says)] = &[
    ("nagbayad (na) (po) si/sina PERSON (ng) N", Says::Way(Hint::CameToUs)),
    ("nagbayad (na) (po) siya/sila (ng) N", Says::Way(Hint::CameToUs)),
    (
        "binayaran (na) ako/kami ni/nina PERSON (ng) N",
        Says::Way(Hint::CameToUs),
    ),
    (
        "binayaran (na) ni/nina PERSON ang utang (niya/nila) (ng) N",
        Says::Way(Hint::CameToUs),
    ),
    ("binayaran (na) niya/nila ang utang (ng) N", Says::Way(Hint::CameToUs)),
    ("bayad ni/nina PERSON N", Says::Way(Hint::CameToUs)),
    ("N bayad ni/nina PERSON", Says::Way(Hint::CameToUs)),
    ("LISTED (already) paid N", Says::Way(Hint::CameToUs)),
    ("PERSON (already) paid me/us N", Says::Way(Hint::CameToUs)),
    ("i was paid N by PERSON", Says::Way(Hint::CameToUs)),
    ("we were paid N by PERSON", Says::Way(Hint::CameToUs)),
    (
        "binayaran (na) ko/namin (na) si/sina PERSON (ng) N",
        Says::Way(Hint::WentOut),
    ),
    (
        "binayaran (na) ko/namin (na) ang THING (ng) N",
        Says::Way(Hint::WentOut),
    ),
    ("nagbayad (na) ako/kami (ng) N", Says::Way(Hint::WentOut)),
    ("nagbayad (na) ako/kami ng THING N", Says::Way(Hint::WentOut)),
    ("i/we (already) paid N", Says::Way(Hint::WentOut)),
    ("i/we (already) paid PERSON N", Says::Way(Hint::WentOut)),
    ("PERSON was/were paid N", Says::Way(Hint::WentOut)),
    ("kinuha ko/namin N", Says::Way(Hint::WentOut)),
    ("i/we took N", Says::Way(Hint::WentOut)),
    ("hindi (pa) nagbayad si/sina PERSON (ng) N", Says::Way(Hint::StillOwed)),
    (
        "hindi (pa) ako/kami binayaran ni/nina PERSON (ng) N",
        Says::Way(Hint::StillOwed),
    ),
    ("wala pang bayad si/sina PERSON N", Says::Way(Hint::StillOwed)),
    ("walang bayad si/sina PERSON N", Says::Way(Hint::StillOwed)),
    ("magbabayad si/sina PERSON (ng) N", Says::Way(Hint::StillOwed)),
    ("utang ni/nina PERSON N", Says::Way(Hint::StillOwed)),
    ("may utang si/sina PERSON N", Says::Way(Hint::StillOwed)),
    ("PERSON did not pay N", Says::Way(Hint::StillOwed)),
    ("PERSON didn't/didnt pay N", Says::Way(Hint::StillOwed)),
    ("PERSON has not paid N", Says::Way(Hint::StillOwed)),
    ("PERSON hasn't/hasnt paid N", Says::Way(Hint::StillOwed)),
    ("PERSON will pay N", Says::Way(Hint::StillOwed)),
    ("PERSON owes (me/us) N", Says::Way(Hint::StillOwed)),
    ("LISTED N unpaid", Says::Way(Hint::StillOwed)),
    ("LABEL N , N pala", Says::TakenBack),
    ("LABEL N , ay N", Says::TakenBack),
    ("LABEL N , (ay) mali (po/pala) , N (pala)", Says::TakenBack),
    ("LABEL N , i mean N", Says::TakenBack),
    ("LABEL N -> N", Says::TakenBack),
    ("LABEL N , (ay) mali (po/pala)", Says::TakenBack),
    ("i-save/isave/save mo (na)", Says::Nothing),
    ("COUNT COUNTED", Says::Count),
    ("COUNT na ANY", Says::Count),
    ("(THING) COUNT MEASURE N", Says::CountThenAmount),
    ("(THING) COUNT ANY TIMES N", Says::Count),
    ("(THING) COUNT ANY TIMES N PER THING", Says::Count),
    ("(THING) COUNT ANY TIG-N", Says::Count),
    ("(THING) COUNT ANY N each/apiece", Says::Count),
    ("(THING) COUNT ANY N PER THING", Says::Count),
    ("(THING) COUNT ANY PER THING N", Says::Count),
];

/// The longest label and the longest name. A longer one is in no form.
const LONGEST: usize = 6;

/// A piece of a sentence as a form sees it. A money mark is left out.
#[derive(Debug, Clone, Copy)]
pub(super) enum Item<'a> {
    Word {
        key: &'a str,
        typed: &'a str,
        is_signal: bool,
    },
    /// An amount, by its position in the cut.
    Number(usize),
    /// A number that can count what comes after it, and an amount for each. Only the cut makes these.
    Count(usize),
    ForEach,
    Sign(char),
    /// An arrow to the right.
    Arrow,
    Comma,
    /// A sign or a count that is in no form.
    Other,
}

impl<'a> Item<'a> {
    pub fn key(&self) -> Option<&'a str> {
        match self {
            Self::Word { key, .. } => Some(key),
            Self::Number(_)
            | Self::Count(_)
            | Self::ForEach
            | Self::Sign(_)
            | Self::Arrow
            | Self::Comma
            | Self::Other => None,
        }
    }

    fn is(&self, word: &str) -> bool {
        self.key() == Some(word)
    }
}

/// The short lists, as their words are compared.
pub(super) struct Known {
    pub people: Vec<Vec<String>>,
    pub places: Vec<Vec<String>>,
}

#[derive(Default)]
struct Filled {
    numbers: Vec<usize>,
    person: Option<Vec<String>>,
}

pub(super) struct Match {
    pub says: Says,
    /// Who fills the slot for a person.
    pub person: Option<Vec<String>>,
    /// The amounts of the form in their order.
    pub numbers: Vec<usize>,
    /// How many items it takes, up to a comma or the end of the sentence.
    pub length: usize,
}

/// The longest form that takes whole clauses from here on, about the words of a sentence.
pub(super) fn matching(items: &[Item], known: &Known) -> Option<Match> {
    longest(items, known, |says| {
        !matches!(says, Says::Count | Says::CountThenAmount)
    })
}

/// The form of a clause with a count.
pub(super) fn matching_a_count(items: &[Item]) -> Option<Match> {
    let known = Known {
        people: Vec::new(),
        places: Vec::new(),
    };
    longest(items, &known, |says| {
        matches!(says, Says::Count | Says::CountThenAmount)
    })
}

fn longest(items: &[Item], known: &Known, is_asked_for: impl Fn(Says) -> bool) -> Option<Match> {
    let forms = FORMS.iter().filter(|(_, says)| is_asked_for(*says));
    let matches = forms.filter_map(|(form, says)| {
        let slots: Vec<&str> = form.split(' ').collect();
        let mut filled = Filled::default();
        let rest = rest_after(&slots, items, *says, known, &mut filled)?;
        Some(Match {
            says: *says,
            person: filled.person,
            numbers: filled.numbers,
            length: items.len() - rest,
        })
    });
    matches.max_by_key(|found| found.length)
}

/// How many items are left after the form, when it ends with a clause.
fn rest_after(slots: &[&str], items: &[Item], says: Says, known: &Known, filled: &mut Filled) -> Option<usize> {
    let Some((slot, slots)) = slots.split_first() else {
        let items = match says {
            Says::Way(_) => tail(items, Some(known)),
            Says::Count | Says::CountThenAmount => tail(items, None),
            Says::TakenBack | Says::Nothing => items,
        };
        return matches!(items.first(), None | Some(Item::Comma)).then_some(items.len());
    };
    if let Some(words) = slot.strip_prefix('(').and_then(|slot| slot.strip_suffix(')')) {
        let with = [&[words], slots].concat();
        return rest_after(&with, items, says, known, filled).or_else(|| rest_after(slots, items, says, known, filled));
    }
    let taken = filled.numbers.len();
    for length in 1..=LONGEST.min(items.len()) {
        let (here, rest) = items.split_at(length);
        if !fits(slot, here, known) {
            continue;
        }
        if let [Item::Number(number) | Item::Count(number)] = here {
            filled.numbers.push(*number);
        }
        if let Some(rest) = rest_after(slots, rest, says, known, filled) {
            if matches!(*slot, "PERSON" | "LISTED") {
                filled.person = Some(keys(here));
            }
            return Some(rest);
        }
        filled.numbers.truncate(taken);
    }
    None
}

fn keys(items: &[Item]) -> Vec<String> {
    let keys = items.iter().filter_map(Item::key);
    keys.map(String::from).collect()
}

fn fits(slot: &str, items: &[Item], known: &Known) -> bool {
    let is_plain = |item: &Item| matches!(item, Item::Word { is_signal: false, .. });
    match (slot, items) {
        ("N", [Item::Number(_)]) | ("->", [Item::Arrow]) | (",", [Item::Comma]) => true,
        ("N" | "->" | ",", _) => false,
        ("LABEL", words) => words.iter().all(is_plain),
        ("THING", [word]) => is_plain(word) && word.key().and_then(common_place).is_none(),
        ("THING", _) => false,
        ("LISTED", words) => is_in_list(words, &known.people),
        ("PERSON", words) => is_in_list(words, &known.people) || is_a_name(words, known),
        ("COUNT", [Item::Count(_)]) | ("TIG-N", [Item::ForEach]) => true,
        ("COUNT" | "TIG-N", _) => false,
        ("TIMES", [Item::Sign(sign)]) => matches!(sign, '@' | '*'),
        ("PER", [Item::Sign(sign)]) => *sign == '/',
        ("COUNTED", [word]) => word.key().is_some_and(|key| is_counted(key) && !can_name_a_cost(key)),
        ("MEASURE", [word]) => word.key().is_some_and(is_measure),
        ("ANY", [word]) => word
            .key()
            .is_some_and(|key| is_counted(key) || has_a_second_meaning(key)),
        ("TIMES", [word]) => ["x", "times", "tig"].iter().any(|times| word.is(times)),
        ("PER", [word]) => ["per", "kada", "bawat"].iter().any(|per| word.is(per)),
        (fixed, [word]) => fixed.split('/').any(|fixed| word.is(fixed)),
        (_, _) => false,
    }
}

fn is_in_list(words: &[Item], list: &[Vec<String>]) -> bool {
    list.iter()
        .any(|name| name.len() == words.len() && name.iter().zip(words).all(|(name, word)| word.is(name)))
}

/// The name of somebody who is not in the list. Words in small letters after a name can say what was paid.
fn is_a_name(words: &[Item], known: &Known) -> bool {
    let has_a_capital = |typed: &str| typed.chars().next().is_some_and(char::is_uppercase);
    words.iter().all(|word| match word {
        Item::Word { key, typed, is_signal } => {
            let can_be_a_name = !is_signal && !is_no_name(key) && place_at(&[*word], known) == 0;
            can_be_a_name && (words.len() == 1 || has_a_capital(typed))
        }
        Item::Number(_) | Item::Count(_) | Item::ForEach | Item::Sign(_) | Item::Arrow | Item::Comma | Item::Other => {
            false
        }
    })
}

/// Words that stand around a name, or in its place.
fn is_no_name(key: &str) -> bool {
    is_doubt(key)
        || matches!(
            key,
            "i" | "we"
                | "he"
                | "she"
                | "they"
                | "you"
                | "it"
                | "me"
                | "us"
                | "ako"
                | "kami"
                | "tayo"
                | "siya"
                | "sila"
                | "ikaw"
                | "ko"
                | "namin"
                | "si"
                | "sina"
                | "ni"
                | "nina"
                | "kay"
                | "kina"
                | "ng"
                | "nang"
                | "sa"
                | "ang"
                | "mga"
                | "the"
                | "a"
                | "an"
                | "to"
                | "for"
                | "of"
                | "by"
                | "at"
                | "and"
                | "para"
                | "na"
                | "po"
                | "pa"
                | "lang"
                | "naman"
                | "ngayon"
                | "today"
                | "kanina"
                | "kahapon"
                | "yesterday"
                | "bukas"
                | "tomorrow"
                | "who"
                | "sino"
                | "was"
                | "were"
                | "has"
                | "hasn't"
                | "did"
                | "didn't"
                | "already"
                | "took"
                | "kinuha"
                | "wala"
                | "walang"
                | "pang"
                | "niya"
                | "nila"
                | "mo"
                | "ay"
        )
}

/// What is left after the closed list of words that can end a clause: small words, a day, and with the short
/// lists "by", "sa" or "via" with a place for money.
fn tail<'a>(mut items: &'a [Item<'a>], known: Option<&Known>) -> &'a [Item<'a>] {
    const WORDS: [&str; 8] = ["po", "na", "lang", "naman", "today", "ngayon", "kanina", "kahapon"];
    loop {
        items = match items {
            [word, rest @ ..] if WORDS.iter().any(|end| word.is(end)) => rest,
            [link, rest @ ..] if ["by", "sa", "via"].iter().any(|by| link.is(by)) => {
                match known.map_or(0, |known| place_at(rest, known)) {
                    0 => return items,
                    words => &rest[words..],
                }
            }
            _ => return items,
        };
    }
}

/// How many words from here on name a place for money: one of the short list, or a word that names one everywhere.
fn place_at(items: &[Item], known: &Known) -> usize {
    match listed_at(items, &known.places) {
        Some(place) => known.places[place].len(),
        None => usize::from(
            items
                .first()
                .and_then(Item::key)
                .is_some_and(|key| common_place(key).is_some()),
        ),
    }
}

/// The longest whole name of a list that stands here.
fn listed_at(items: &[Item], list: &[Vec<String>]) -> Option<usize> {
    let is_here = |name: &[String]| {
        let words = items.get(..name.len()).unwrap_or_default();
        let is_it = |(name, word): (&String, &Item)| word.is(name) || word.key().and_then(common_place) == Some(name);
        !name.is_empty() && words.len() == name.len() && name.iter().zip(words).all(is_it)
    };
    let here = (0..list.len()).filter(|name| is_here(&list[*name]));
    here.max_by_key(|name| list[*name].len())
}

/// A place for money that the words name: a line of the short list, or a common word that no single line has.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Place {
    Listed(usize),
    Drawer,
    Unclear,
}

/// The places and the people of the lists that these words name. The words of a whole listed place name nothing else,
/// and a common word beside them, as in "BPI bank", names no second place.
pub(super) fn named(items: &[Item], known: &Known) -> (Vec<Place>, Vec<Vec<String>>) {
    let (mut places, mut people) = (Vec::new(), Vec::new());
    let mut ends_a_listed_place = false;
    let mut at = 0;
    while at < items.len() {
        let here = &items[at..];
        let mut length = 1;
        let was_after_a_listed_place = std::mem::take(&mut ends_a_listed_place);
        if let Some(place) = listed_at(here, &known.places) {
            places.push(Place::Listed(place));
            length = known.places[place].len();
            ends_a_listed_place = true;
        } else if let Some(person) = listed_at(here, &known.people) {
            people.push(known.people[person].clone());
            length = known.people[person].len();
        } else if let Some(common) = here[0].key().and_then(common_place) {
            let is_beside = was_after_a_listed_place || listed_at(&here[1..], &known.places).is_some();
            if common == "drawer" || !is_beside {
                places.push(place_of(common, known));
            }
        }
        at += length;
    }
    (places, people)
}

/// "Bank" is the line "bpi_bank" when no other line has the word.
fn place_of(common: &str, known: &Known) -> Place {
    if matches!(common, "cash" | "drawer") {
        return Place::Drawer;
    }
    let has_it = |place: &usize| known.places[*place].iter().any(|word| word == common);
    let places: Vec<usize> = (0..known.places.len()).filter(has_it).collect();
    match places.as_slice() {
        [place] => Place::Listed(*place),
        _ => Place::Unclear,
    }
}

/// One word for all the spellings of a place that has a name everywhere.
pub(super) fn common_place(key: &str) -> Option<&'static str> {
    match key {
        "gcash" | "g-cash" => Some("gcash"),
        "maya" | "paymaya" => Some("maya"),
        "bank" | "bangko" => Some("bank"),
        "card" => Some("card"),
        "cash" => Some("cash"),
        "kaha" | "drawer" => Some("drawer"),
        _ => None,
    }
}

/// Whether an answer names the person that the sentence names. A title can be left out for a person of the list.
pub(super) fn is_same_person(said: &[String], answer: &str, is_listed: bool) -> bool {
    const TITLES: [&str; 16] = [
        "aling", "mang", "ate", "kuya", "tita", "tito", "nanay", "tatay", "mr", "mrs", "ms", "gng", "g", "dr", "sir",
        "maam",
    ];
    let answer = words_of_a_name(answer);
    let without_a_title = |name: &[String]| -> Vec<String> {
        name.iter()
            .filter(|word| !TITLES.contains(&word.as_str()))
            .cloned()
            .collect()
    };
    said == answer || (is_listed && without_a_title(said) == without_a_title(&answer))
}

/// The words of a name in a short list, such as "box_at_home" and "Aling Nene".
pub(super) fn words_of_a_name(name: &str) -> Vec<String> {
    let words = name.split(|sign: char| sign.is_whitespace() || matches!(sign, '_' | '.'));
    words.filter(|word| !word.is_empty()).map(name_key).collect()
}
