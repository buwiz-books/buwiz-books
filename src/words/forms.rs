//! The clause forms: the only clauses with a signal that say something sure. The tables in section 12 of
//! docs/plans/blueprint/steps/step-1.md have the same rows.

use super::signals::is_doubt;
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
}

/// A form is matched from the first word of a clause to the last one, and a comma goes on to the next clause.
///
/// "(na)" can be left out, and "si/sina" is one of the two. N is a number with or without a money mark. PERSON is a name:
/// a person of the short list, one word, or words that all begin with a capital. LISTED is a person of the short list.
/// LABEL is one word or more, and THING is one word. After a form about the way of the money a tail can come: see `tail`.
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
    ("PERSON didn't pay N", Says::Way(Hint::StillOwed)),
    ("PERSON has not paid N", Says::Way(Hint::StillOwed)),
    ("PERSON hasn't paid N", Says::Way(Hint::StillOwed)),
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
    /// An arrow to the right.
    Arrow,
    Comma,
    /// A sign or a count that is in no form.
    Other,
}

impl Item<'_> {
    fn is(&self, word: &str) -> bool {
        matches!(self, Self::Word { key, .. } if *key == word)
    }
}

/// The short lists, as their words are compared.
pub(super) struct Known {
    pub people: Vec<Vec<String>>,
    pub places: Vec<Vec<String>>,
}

pub(super) struct Match {
    pub says: Says,
    /// The amounts of the form in their order.
    pub numbers: Vec<usize>,
    /// How many items it takes, up to a comma or the end of the sentence.
    pub length: usize,
}

/// The longest form that takes whole clauses from here on.
pub(super) fn matching(items: &[Item], known: &Known) -> Option<Match> {
    let matches = FORMS.iter().filter_map(|(form, says)| {
        let slots: Vec<&str> = form.split(' ').collect();
        let mut numbers = Vec::new();
        let has_a_tail = matches!(says, Says::Way(_));
        let rest = rest_after(&slots, items, has_a_tail, known, &mut numbers)?;
        Some(Match {
            says: *says,
            numbers,
            length: items.len() - rest,
        })
    });
    matches.max_by_key(|found| found.length)
}

/// How many items are left after the form, when it ends with a clause.
fn rest_after(
    slots: &[&str],
    items: &[Item],
    has_a_tail: bool,
    known: &Known,
    numbers: &mut Vec<usize>,
) -> Option<usize> {
    let Some((slot, slots)) = slots.split_first() else {
        let items = if has_a_tail { tail(items, known) } else { items };
        return matches!(items.first(), None | Some(Item::Comma)).then_some(items.len());
    };
    if let Some(words) = slot.strip_prefix('(').and_then(|slot| slot.strip_suffix(')')) {
        let with = [&[words], slots].concat();
        return rest_after(&with, items, has_a_tail, known, numbers)
            .or_else(|| rest_after(slots, items, has_a_tail, known, numbers));
    }
    let taken = numbers.len();
    for length in 1..=LONGEST.min(items.len()) {
        let (here, rest) = items.split_at(length);
        if !fits(slot, here, known) {
            continue;
        }
        numbers.extend(here.iter().filter_map(|item| match item {
            Item::Number(number) => Some(*number),
            Item::Word { .. } | Item::Arrow | Item::Comma | Item::Other => None,
        }));
        if let Some(rest) = rest_after(slots, rest, has_a_tail, known, numbers) {
            return Some(rest);
        }
        numbers.truncate(taken);
    }
    None
}

fn fits(slot: &str, items: &[Item], known: &Known) -> bool {
    let is_plain = |item: &Item| matches!(item, Item::Word { is_signal: false, .. });
    match (slot, items) {
        ("N", [Item::Number(_)]) | ("->", [Item::Arrow]) | (",", [Item::Comma]) => true,
        ("N" | "->" | ",", _) => false,
        ("LABEL", words) => words.iter().all(is_plain),
        ("THING", [word]) => is_plain(word),
        ("THING", _) => false,
        ("LISTED", words) => is_in_list(words, &known.people),
        ("PERSON", words) => is_in_list(words, &known.people) || is_a_name(words, known),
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
        Item::Number(_) | Item::Arrow | Item::Comma | Item::Other => false,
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

/// What is left after the closed list of words that can end a clause: small words, a day, and "by", "sa" or "via" with a
/// place for money.
fn tail<'a>(mut items: &'a [Item<'a>], known: &Known) -> &'a [Item<'a>] {
    const WORDS: [&str; 8] = ["po", "na", "lang", "naman", "today", "ngayon", "kanina", "kahapon"];
    loop {
        items = match items {
            [word, rest @ ..] if WORDS.iter().any(|end| word.is(end)) => rest,
            [link, rest @ ..] if ["by", "sa", "via"].iter().any(|by| link.is(by)) && place_at(rest, known) > 0 => {
                &rest[place_at(rest, known)..]
            }
            _ => return items,
        };
    }
}

/// How many words from here on name a place for money: one of the short list, or a word that names one everywhere.
pub(super) fn place_at(items: &[Item], known: &Known) -> usize {
    let listed = known.places.iter().filter(|name| {
        let words = items.get(..name.len());
        !name.is_empty() && words.is_some_and(|words| name.iter().zip(words).all(|(name, word)| word.is(name)))
    });
    let is_common = matches!(items.first(), Some(Item::Word { key, .. }) if common_place(key).is_some());
    listed.map(Vec::len).max().unwrap_or(usize::from(is_common))
}

/// The word of a place as the short list has it.
pub(super) fn common_place(key: &str) -> Option<&'static str> {
    match key {
        "gcash" | "g-cash" => Some("gcash"),
        "maya" | "paymaya" => Some("maya"),
        "bank" | "bangko" => Some("bank"),
        "card" => Some("card"),
        "cash" => Some("cash"),
        _ => None,
    }
}

/// The words of a name in a short list, such as "box_at_home" and "Aling Nene".
pub(super) fn words_of_a_name(name: &str) -> Vec<String> {
    let words = name.split(|sign: char| sign.is_whitespace() || matches!(sign, '_' | '.'));
    words.filter(|word| !word.is_empty()).map(name_key).collect()
}
