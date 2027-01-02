//! The clause forms: the only clauses with a signal that say something sure. The tables in section 12 of
//! docs/plans/blueprint/steps/step-1.md have the same rows.

use std::ops::Range;

use super::numbers::{Spelled, spelled};
use super::signals::{has_its_own_meaning, is_doubt, is_harmless};
use super::slip::Lists;
use super::{
    can_name_a_cost, has_a_second_meaning, is_any_month, is_container, is_counted, is_measure, is_money_word, is_month,
    is_percent_word, number_words,
};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Hint {
    CameToUs,
    WentOut,
    StillOwed,
}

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
    /// The numbers are a date, and an amount with a money mark can come after it.
    Date,
    /// The same, only in the first clause of the text or of a line. In the middle of a list "August 20" can be a person
    /// and an amount.
    DateAtTheStart,
}

/// A form is matched from the first word of a clause to the last one, and a comma goes on to the next clause.
///
/// "(na)" can be left out, and "si/sina" is one of the two. N is a number with or without a money mark. PERSON is a name:
/// a person of the short list, one word, or words that all begin with a capital. LISTED is a person of the short list.
/// LABEL is one word or more, and THING is one word that is no place for money. In the forms of a count it is no
/// name.
///
/// In the forms of a count, COUNT is a number below 100 without a money mark. COUNTED is a thing that is counted and can
/// not name a cost, MEASURE is such as "kilo" and no container, and ANY is each word that is counted. TIMES is "@", "*",
/// "x", "times" or "tig", PER is "/", "per", "kada" or "bawat", and TIG-N is such as "tig-400".
///
/// In the forms of a date, MONTH is a month with no other meaning and ANY-MONTH each of them. DAY is 1 to 31, also such as
/// "18th", "ika-18" and "18-20", YEAR is such as 2027, DATE is a date in digits with its year, and SHORT-DATE is such as
/// 1/18. LEAD is a word such as "noong" that begins a date, and ₱N is an amount with a money mark.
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
    ("i/we (already) paid LABEL N", Says::Way(Hint::WentOut)),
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
    ("(THING) COUNT ANY N each/apiece/ea", Says::Count),
    ("(THING) COUNT ANY N PER THING", Says::Count),
    ("(THING) COUNT ANY PER THING N", Says::Count),
    ("LEAD MONTH DAY (₱N)", Says::Date),
    ("LEAD MONTH DAY to/hanggang DAY (₱N)", Says::Date),
    ("MONTH DAY to/hanggang DAY (₱N)", Says::DateAtTheStart),
    ("(LEAD) ANY-MONTH DAY to/hanggang DAY (,) YEAR", Says::Date),
    ("MONTH DAY (₱N)", Says::DateAtTheStart),
    ("(LEAD) ANY-MONTH DAY (,) YEAR", Says::Date),
    ("LEAD (ika) DAY (ng) MONTH (₱N)", Says::Date),
    ("(ika) DAY (ng) MONTH (₱N)", Says::DateAtTheStart),
    ("(LEAD) (ika) DAY (ng) ANY-MONTH (,) YEAR", Says::Date),
    ("(LEAD) DATE (₱N)", Says::Date),
    ("LEAD SHORT-DATE (₱N)", Says::Date),
    ("SHORT-DATE (₱N)", Says::DateAtTheStart),
];

/// The longest label and the longest name. A longer one is in no form.
const LONGEST: usize = 6;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum DatePart {
    Day,
    Year,
    /// In digits, with its year.
    Whole,
    /// In digits, without a year.
    Short,
}

/// A piece of a sentence as a form sees it. A money mark is left out.
#[derive(Debug, Clone, Copy)]
pub(super) enum Item<'a> {
    Word {
        key: &'a str,
        typed: &'a str,
        is_signal: bool,
        is_a_name: bool,
    },
    /// An amount, by its position in the cut.
    Number(usize),
    /// A number that can count what comes after it, and an amount for each. Only the cut makes these.
    Count(usize),
    /// A number that can be a part of a date. Only the cut makes these.
    Date(usize, DatePart),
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
            | Self::Date(..)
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
#[derive(Default)]
pub(super) struct Known {
    pub people: Vec<Vec<String>>,
    pub places: Vec<Vec<String>>,
    spelled: Vec<Vec<Spelled>>,
}

impl Known {
    pub fn of(lists: &Lists) -> Self {
        let words_of_a_place = |name: &String| -> Vec<String> {
            let words = words_of_a_name(name).into_iter();
            words
                .map(|word| common_place(&word).map_or(word, String::from))
                .collect()
        };
        Self {
            people: lists.people.iter().map(|name| words_of_a_name(name)).collect(),
            places: lists.places.iter().map(words_of_a_place).collect(),
            spelled: lists
                .people
                .iter()
                .chain(&lists.places)
                .map(|name| spelled(name))
                .collect(),
        }
    }

    fn names(&self) -> impl Iterator<Item = &Vec<String>> {
        self.people.iter().chain(&self.places)
    }

    /// Where a whole name of the lists stands in this text, also a common place in another spelling.
    pub fn whole_names(&self, text: &str) -> Vec<Range<usize>> {
        let pieces = spelled(text);
        let same_place = |name: &[Spelled], first: &Spelled| {
            let is_one = name.iter().filter(|piece| piece.token.is_some()).count() == 1;
            let place = |piece: &Spelled| piece.token.as_deref().and_then(common_place);
            is_one
                && place(first)
                    .is_some_and(|common| name[0].token.as_deref() == Some(common) || place(&name[0]) == Some(common))
        };
        (0..pieces.len())
            .filter_map(|at| {
                let rest = &pieces[at..];
                let token = rest.iter().position(|piece| piece.is_end).map_or(1, |end| end + 1);
                let lengths = self.spelled.iter().filter_map(|name| {
                    length_of_a_name(name, rest).or_else(|| same_place(name, &rest[0]).then_some(token))
                });
                lengths.max().map(|length| rest[0].at.start..rest[length - 1].at.end)
            })
            .collect()
    }

    /// Whether a word is a name where it stands: a word of a whole listed name, a word that only one listed name has and
    /// that says nothing by itself, or the word after "si", "ni" and "kay", also after a title. `before` has the words
    /// before it, the nearest one first.
    ///
    /// Decided: a name is never a signal, a month, or a thing that is counted, because "sweldo ni August 20" and "utang ni
    /// Dong 200" are amounts.
    pub fn is_a_name_here<'a>(
        &self,
        mut before: impl Iterator<Item = &'a str>,
        (key, typed): (&str, &str),
        is_whole: bool,
    ) -> bool {
        let has_it = |name: &&Vec<String>| name.iter().any(|word| is_same_word(word, key));
        let is_listed = || is_whole || (can_stand_alone(key, typed) && self.names().filter(has_it).count() == 1);
        let mut follows = || {
            let link = before.find(|word| !is_title(word));
            matches!(link, Some("si" | "sina" | "ni" | "nina" | "kay" | "kina"))
        };
        !is_no_name(key) && (is_listed() || follows())
    }
}

/// Whether a word of a name says nothing else when it is alone.
fn can_stand_alone(key: &str, typed: &str) -> bool {
    key.chars().count() > 1 && !has_its_own_meaning(key, typed) && !is_percent_word(key) && key != "change"
}

/// Whether one word of a longer name of a place can mean that place. A small word, a title and a word for an amount do not.
pub(super) fn can_mean_a_place(key: &str) -> bool {
    can_stand_alone(key, key)
        && !is_no_name(key)
        && !is_title(key)
        && !is_money_word(key)
        && !is_harmless(key)
        && !matches!(key, "on" | "in")
        && number_words(key).is_none()
}

/// Whether a word is this one of a listed name, also in another spelling of a common place.
fn is_same_word(name: &str, word: &str) -> bool {
    name == word || common_place(word) == Some(name)
}

pub(super) struct Match {
    pub says: Says,
    /// The amounts of the form in their order.
    pub numbers: Vec<usize>,
    /// How many items it takes, up to a comma or the end of the sentence.
    pub length: usize,
}

/// The longest form that takes whole clauses from here on, about the words of a sentence.
pub(super) fn matching(items: &[Item], known: &Known) -> Option<Match> {
    longest(items, known, |says| {
        matches!(says, Says::Way(_) | Says::TakenBack | Says::Nothing)
    })
}

pub(super) fn matching_a_count(items: &[Item]) -> Option<Match> {
    longest(items, &Known::default(), |says| {
        matches!(says, Says::Count | Says::CountThenAmount)
    })
}

/// The form of a date from here on, in the first clause of a line or in another one.
pub(super) fn matching_a_date(items: &[Item], is_at_the_start: bool) -> Option<Match> {
    longest(items, &Known::default(), |says| {
        says == Says::Date || (is_at_the_start && says == Says::DateAtTheStart)
    })
}

fn longest(items: &[Item], known: &Known, is_asked_for: impl Fn(Says) -> bool) -> Option<Match> {
    let forms = FORMS.iter().filter(|(_, says)| is_asked_for(*says));
    let matches = forms.filter_map(|(form, says)| {
        let slots: Vec<&str> = form.split(' ').collect();
        let mut numbers = Vec::new();
        let rest = rest_after(&slots, items, *says, known, &mut numbers)?;
        Some(Match {
            says: *says,
            numbers,
            length: items.len() - rest,
        })
    });
    matches.max_by_key(|found| found.length)
}

/// How many items are left after the form, when it ends with a clause.
fn rest_after(slots: &[&str], items: &[Item], says: Says, known: &Known, numbers: &mut Vec<usize>) -> Option<usize> {
    let Some((slot, slots)) = slots.split_first() else {
        let items = match says {
            Says::Way(_) => tail(items, Some(known)),
            Says::Count | Says::CountThenAmount => tail(items, None),
            Says::TakenBack | Says::Nothing | Says::Date | Says::DateAtTheStart => items,
        };
        return matches!(items.first(), None | Some(Item::Comma)).then_some(items.len());
    };
    if let Some(words) = slot.strip_prefix('(').and_then(|slot| slot.strip_suffix(')')) {
        let with = [&[words], slots].concat();
        return rest_after(&with, items, says, known, numbers)
            .or_else(|| rest_after(slots, items, says, known, numbers));
    }
    let taken = numbers.len();
    for length in 1..=LONGEST.min(items.len()) {
        let (here, rest) = items.split_at(length);
        // "Ben 50 kilo 300" and "Seabank 50 kilo 300": a name before a count can have an amount of its own.
        let is_about_a_count = matches!(says, Says::Count | Says::CountThenAmount);
        let has_a_name = here
            .iter()
            .any(|item| matches!(item, Item::Word { is_a_name: true, .. }));
        if !fits(slot, here, known) || (is_about_a_count && has_a_name) {
            continue;
        }
        if let [Item::Number(number) | Item::Count(number) | Item::Date(number, _)] = here {
            numbers.push(*number);
        }
        if let Some(rest) = rest_after(slots, rest, says, known, numbers) {
            return Some(rest);
        }
        numbers.truncate(taken);
    }
    None
}

fn fits(slot: &str, items: &[Item], known: &Known) -> bool {
    let is_plain = |item: &Item| matches!(item, Item::Word { is_signal: false, .. });
    match (slot, items) {
        ("N" | "₱N", [Item::Number(_)]) | ("->", [Item::Arrow]) | (",", [Item::Comma]) => true,
        ("N" | "₱N" | "->" | ",", _) => false,
        ("LABEL", words) => words.iter().all(is_plain),
        ("THING", [word]) => is_plain(word) && word.key().and_then(common_place).is_none(),
        ("THING", _) => false,
        ("LISTED", words) => is_in_list(words, &known.people),
        ("PERSON", words) => is_in_list(words, &known.people) || is_a_name(words),
        ("COUNT", [Item::Count(_)]) | ("TIG-N", [Item::ForEach]) => true,
        ("COUNT" | "TIG-N", _) => false,
        ("DAY", [Item::Date(_, DatePart::Day)])
        | ("YEAR", [Item::Date(_, DatePart::Year)])
        | ("DATE", [Item::Date(_, DatePart::Whole)])
        | ("SHORT-DATE", [Item::Date(_, DatePart::Short)]) => true,
        ("DAY" | "YEAR" | "DATE" | "SHORT-DATE", _) => false,
        (
            "MONTH",
            [
                Item::Word {
                    key, is_a_name: false, ..
                },
            ],
        ) => is_month(key),
        (
            "ANY-MONTH",
            [
                Item::Word {
                    key, is_a_name: false, ..
                },
            ],
        ) => is_any_month(key),
        ("MONTH" | "ANY-MONTH", _) => false,
        ("LEAD", [word]) => ["noong", "on", "petsa", "date"].iter().any(|lead| word.is(lead)),
        ("LEAD", [first, second]) => (first.is("today") && second.is("is")) || (first.is("ngayon") && second.is("ay")),
        ("TIMES", [Item::Sign(sign)]) => matches!(sign, '@' | '*'),
        ("PER", [Item::Sign(sign)]) => *sign == '/',
        ("COUNTED", [word]) => word.key().is_some_and(|key| is_counted(key) && !can_name_a_cost(key)),
        ("MEASURE", [word]) => word.key().is_some_and(|key| is_measure(key) && !is_container(key)),
        ("ANY", [word]) => word
            .key()
            .is_some_and(|key| is_counted(key) || has_a_second_meaning(key)),
        ("TIMES", [word]) => ["x", "times", "tig"].iter().any(|times| word.is(times)),
        ("PER", [word]) => ["per", "kada", "bawat"].iter().any(|per| word.is(per)),
        (fixed, [word]) => fixed.split('/').any(|fixed| word.is(fixed)),
        (_, _) => false,
    }
}

const TITLES: [&str; 20] = [
    "aling", "mang", "ate", "kuya", "tita", "tito", "nanay", "tatay", "lola", "lolo", "mr", "mrs", "ms", "gng", "g",
    "dr", "sir", "ma'am", "maam", "mam",
];

pub(super) fn is_title(key: &str) -> bool {
    TITLES.contains(&key)
}

fn is_in_list(words: &[Item], people: &[Vec<String>]) -> bool {
    let words = words.iter().map(Item::key).collect::<Option<Vec<&str>>>();
    words.is_some_and(|words| person_in_list(&words, people).is_some())
}

/// The one person of the list with this name. A title can be left out when only one person fits.
pub(super) fn person_in_list<'a>(words: &[&str], people: &'a [Vec<String>]) -> Option<&'a Vec<String>> {
    let rest: Vec<&str> = words.iter().copied().filter(|word| !is_title(word)).collect();
    let fits = |name: &&Vec<String>| name.iter().filter(|word| !is_title(word)).eq(&rest);
    let mut fitting = people.iter().filter(fits);
    let only = fitting.next().filter(|_| !rest.is_empty() && fitting.next().is_none());
    people.iter().find(|name| name.iter().eq(words)).or(only)
}

/// The name of somebody who is not in the list. Words in small letters after a name can say what was paid.
///
/// Decided: capitals say something only beside small letters, because in "NAGBAYAD SI TESS KURYENTE 150" each word has one.
fn is_a_name(words: &[Item]) -> bool {
    let has_a_capital = |typed: &str| typed.chars().next().is_some_and(char::is_uppercase);
    let has_a_small_letter =
        |word: &Item| matches!(word, Item::Word { typed, .. } if typed.chars().any(char::is_lowercase));
    let have_capitals = words.len() == 1 || words.iter().any(has_a_small_letter);
    have_capitals
        && words.iter().all(|word| match word {
            Item::Word {
                key, typed, is_signal, ..
            } => !is_signal && !is_no_name(key) && (words.len() == 1 || has_a_capital(typed)),
            Item::Number(_)
            | Item::Count(_)
            | Item::Date(..)
            | Item::ForEach
            | Item::Sign(_)
            | Item::Arrow
            | Item::Comma
            | Item::Other => false,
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
    let is_it = |(name, word): (&String, &Item)| word.key().is_some_and(|word| is_same_word(name, word));
    let is_here = |name: &&Vec<String>| name.len() <= items.len() && name.iter().zip(items).all(is_it);
    let listed = known.places.iter().filter(is_here).map(Vec::len).max();
    let is_common = match items.first() {
        Some(Item::Word { key, is_a_name, .. }) => !is_a_name && common_place(key).is_some(),
        _ => false,
    };
    listed.unwrap_or(0).max(usize::from(is_common))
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

/// The words of a name in a short list, such as "box_at_home" and "Aling Nene".
pub(super) fn words_of_a_name(name: &str) -> Vec<String> {
    let words = spelled(name).into_iter().filter_map(|piece| piece.token);
    words.filter(|word| word != ".").collect()
}

/// How many of these pieces are this name, when they begin with it.
///
/// Decided: a name that is written as it is listed is found, whatever stands beside it, and a point after its letters can
/// be left out. A point that the name does not have is only in it after a title or a word of two letters, because every
/// other one ends a sentence. The price is that "Cruz Mfg" does not find "Cruz M.f.g".
pub(super) fn length_of_a_name(name: &[Spelled], rest: &[Spelled]) -> Option<usize> {
    rest.first()?.token.as_ref()?;
    let mut at = 0;
    for (position, piece) in name.iter().enumerate() {
        let is = |at: usize, key: &str| rest.get(at).is_some_and(|said| said.key == key);
        let is_short = at > 0 && (rest[at - 1].is_a_title || rest[at - 1].key.chars().count() <= 2);
        let is_after_letters = position > 0 && name[position - 1].key.chars().all(char::is_alphabetic);
        at += match piece.key.as_str() {
            key if is(at, key) => 1,
            "." if is_after_letters => 0,
            key if is_short && is(at, ".") && is(at + 1, key) => 2,
            _ => return None,
        };
    }
    (at > 0 && rest[at - 1].is_end).then_some(at)
}
