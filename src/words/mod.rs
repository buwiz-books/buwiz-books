//! Reads a sentence about an evening. Text goes in, and numbers with names and a checked answer come out. Only `ask_ai`
//! and `exam` ask somebody else. This file holds the words of languages, not of countries.

pub mod ask_ai;
pub mod card;
pub mod exam;
pub mod forms;
mod lost_names;
pub mod names;
pub mod numbers;
pub mod passed;
mod said;
pub mod signals;
pub mod slip;

use std::collections::HashSet;
use std::sync::LazyLock;

/// A part of a number in words.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Part {
    /// 1 to 9.
    Unit(i64),
    /// 10 to 19.
    Teen(i64),
    /// 20, 30 and so on to 90.
    Tens(i64),
    /// 100, 200 and so on to 900, in one word.
    Hundreds(i64),
    /// The word that makes hundreds of the unit before it.
    Hundred,
    Thousand,
    /// A thousand in one word, such as "sanlibo".
    OneThousand,
    /// A thousand that needs no number before it, but can have one: "mil", "dos mil".
    Mil,
    /// A word of a number that our code never adds up, such as "kalahati".
    Loose,
    At,
    And,
}

/// A part, and whether it is Tagalog. Tagalog puts "at" before the last small part, so without it two numbers can be
/// meant.
#[derive(Debug, Clone, Copy, PartialEq)]
struct NumberWord {
    part: Part,
    is_tagalog: bool,
}

const LOOSE: NumberWord = NumberWord {
    part: Part::Loose,
    is_tagalog: false,
};

/// Longer than any number that somebody writes in one word.
const LONGEST_NUMBER: usize = 64;

type NumberList = &'static [(Part, &'static [&'static str])];

static TAGALOG: NumberList = &[
    (Part::Unit(1), &["isa"]),
    (Part::Unit(2), &["dalawa"]),
    (Part::Unit(3), &["tatlo"]),
    (Part::Unit(4), &["apat"]),
    (Part::Unit(5), &["lima"]),
    (Part::Unit(6), &["anim"]),
    (Part::Unit(7), &["pito"]),
    (Part::Unit(8), &["walo"]),
    (Part::Unit(9), &["siyam"]),
    (Part::Teen(10), &["sampu"]),
    (Part::Teen(11), &["labingisa", "labinisa"]),
    (Part::Teen(12), &["labindalawa", "labingdalawa"]),
    (Part::Teen(13), &["labintatlo", "labingtatlo"]),
    (Part::Teen(14), &["labingapat", "labinapat"]),
    (Part::Teen(15), &["labinlima", "labinglima"]),
    (Part::Teen(16), &["labinganim", "labinanim"]),
    (Part::Teen(17), &["labimpito", "labingpito"]),
    (Part::Teen(18), &["labingwalo", "labinwalo"]),
    (Part::Teen(19), &["labinsiyam", "labingsiyam"]),
    (Part::Tens(20), &["dalawampu"]),
    (Part::Tens(30), &["tatlumpu", "tatlompu"]),
    (Part::Tens(40), &["apatnapu"]),
    (Part::Tens(50), &["limampu"]),
    (Part::Tens(60), &["animnapu"]),
    (Part::Tens(70), &["pitumpu", "pitompu"]),
    (Part::Tens(80), &["walumpu", "walompu"]),
    (Part::Tens(90), &["siyamnapu"]),
    (Part::Hundreds(100), &["sandaan", "isandaan", "isangdaan"]),
    (Part::Hundreds(200), &["dalawandaan", "dalawangdaan"]),
    (Part::Hundreds(300), &["tatlondaan", "tatlongdaan"]),
    (Part::Hundreds(400), &["apatnaraan", "apatnadaan"]),
    (Part::Hundreds(500), &["limandaan", "limangdaan"]),
    (Part::Hundreds(600), &["animnaraan", "animnadaan"]),
    (Part::Hundreds(700), &["pitondaan", "pitongdaan"]),
    (Part::Hundreds(800), &["walondaan", "walongdaan"]),
    (Part::Hundreds(900), &["siyamnaraan", "siyamnadaan"]),
    (Part::Hundred, &["daan", "raan"]),
    (Part::Thousand, &["libo"]),
    (Part::OneThousand, &["sanlibo", "isanlibo", "isanglibo"]),
    (Part::Loose, &["kalahati", "milyon", "bilyon", "pu", "napu"]),
];

/// Spanish numbers in the spelling of today and in the old one, and English numbers. "Once" is left out: it is an
/// English word.
static SPANISH_STYLE_AND_ENGLISH: NumberList = &[
    (Part::Unit(1), &["uno", "one"]),
    (Part::Unit(2), &["dos", "two"]),
    (Part::Unit(3), &["tres", "three"]),
    (
        Part::Unit(4),
        &["kuwatro", "kwatro", "kuatro", "cuatro", "quatro", "four"],
    ),
    (Part::Unit(5), &["singko", "sinko", "cinco", "sinco", "five"]),
    (Part::Unit(6), &["sais", "seis", "six"]),
    (Part::Unit(7), &["siyete", "syete", "siete", "seven"]),
    (Part::Unit(8), &["otso", "ocho", "eight"]),
    (Part::Unit(9), &["nuwebe", "nwebe", "nuebe", "nueve", "nine"]),
    (Part::Teen(10), &["diyes", "dies", "diez", "ten"]),
    (Part::Teen(11), &["onse", "eleven"]),
    (Part::Teen(12), &["dose", "doce", "twelve"]),
    (Part::Teen(13), &["trese", "trece", "thirteen"]),
    (Part::Teen(14), &["katorse", "catorce", "fourteen"]),
    (Part::Teen(15), &["kinse", "quince", "fifteen"]),
    (Part::Teen(16), &["disisais", "dieciseis", "sixteen"]),
    (Part::Teen(17), &["disisiyete", "disisyete", "diecisiete", "seventeen"]),
    (Part::Teen(18), &["disiotso", "dieciocho", "eighteen"]),
    (Part::Teen(19), &["disinuwebe", "disinwebe", "diecinueve", "nineteen"]),
    (
        Part::Tens(20),
        &["beynte", "beinte", "bente", "baynte", "veinte", "twenty"],
    ),
    (Part::Tens(30), &["trenta", "treinta", "thirty"]),
    (
        Part::Tens(40),
        &["kuwarenta", "kwarenta", "cuarenta", "forty", "fourty"],
    ),
    (
        Part::Tens(50),
        &[
            "singkwenta",
            "singkuwenta",
            "sinkwenta",
            "sinkuwenta",
            "cincuenta",
            "fifty",
        ],
    ),
    (Part::Tens(60), &["sesenta", "sisenta", "sixty"]),
    (Part::Tens(70), &["setenta", "sitenta", "seventy"]),
    (Part::Tens(80), &["otsenta", "ochenta", "eighty"]),
    (Part::Tens(90), &["nobenta", "noventa", "ninety"]),
    (Part::Hundreds(100), &["siyento", "syento", "siento", "ciento", "cien"]),
    (
        Part::Hundreds(200),
        &["dosyentos", "dosientos", "dossientos", "doscientos"],
    ),
    (
        Part::Hundreds(300),
        &["tresyentos", "tresientos", "tressientos", "trescientos"],
    ),
    (
        Part::Hundreds(400),
        &[
            "kuwatrosyentos",
            "kwatrosyentos",
            "kuwatrosientos",
            "kwatrosientos",
            "cuatrocientos",
        ],
    ),
    (
        Part::Hundreds(500),
        &["kinyentos", "kinientos", "quinyentos", "quinientos"],
    ),
    (Part::Hundreds(600), &["saisyentos", "saisientos", "seiscientos"]),
    (Part::Hundreds(700), &["siyetesyentos", "siyetesientos", "setecientos"]),
    (Part::Hundreds(800), &["otsosyentos", "otsosientos", "ochocientos"]),
    (Part::Hundreds(900), &["nuwebesyentos", "nuwebesientos", "novecientos"]),
    (Part::Hundred, &["siyentos", "syentos", "sientos", "hundred"]),
    (Part::Mil, &["mil"]),
    (Part::Thousand, &["thousand", "grand"]),
    (Part::Loose, &["medya", "sero", "half", "million", "billion", "zero"]),
];

/// The parts in one word, such as "libo't", "sandaa't", "trenta'y" or "twenty-five".
fn number_words(key: &str) -> Option<Vec<NumberWord>> {
    if ["alas-", "ika-", "pang-"].iter().any(|head| key.starts_with(head)) {
        return None;
    }
    if key.len() > LONGEST_NUMBER {
        let has_a_number = key.split(['-', '\'']).any(|part| number_word(part).is_some());
        return has_a_number.then(|| vec![LOOSE]);
    }
    if let Some((before, after)) = key.split_once("'t").or_else(|| key.split_once("'y")) {
        return joined_words(before, after);
    }
    if let Some(word) = number_word(&key.replace('-', "")) {
        return Some(vec![word]);
    }
    if let Some(words) = with_a_scale_at_its_end(key) {
        return Some(words.to_vec());
    }
    let parts: Vec<&str> = key.split('-').collect();
    // "Isa-isa" is "one by one".
    if key == "isa-isa" {
        return None;
    }
    let words: Vec<Option<NumberWord>> = parts.into_iter().map(number_word).collect();
    let has_a_number = words.iter().any(Option::is_some);
    has_a_number.then(|| words.into_iter().map(|word| word.unwrap_or(LOOSE)).collect())
}

/// Two words in one, with the short form of "at" or "y" between them. It can take the last "n" of the first one.
fn joined_words(before: &str, after: &str) -> Option<Vec<NumberWord>> {
    let first = number_words(before).or_else(|| number_words(&format!("{before}n")));
    let joint = NumberWord {
        part: Part::At,
        is_tagalog: true,
    };
    if after.is_empty() {
        let mut words = first?;
        words.push(joint);
        return Some(words);
    }
    match (first, number_words(after.trim_start_matches('-'))) {
        (Some(first), Some(second)) => Some([first, vec![joint], second].concat()),
        (None, None) => None,
        (Some(_), None) | (None, Some(_)) => Some(vec![LOOSE]),
    }
}

/// "Limanglibo", "apatnalibo" and "twothousand". The hundreds of Tagalog are in the list.
fn with_a_scale_at_its_end(key: &str) -> Option<[NumberWord; 2]> {
    let scales = TAGALOG.iter().chain(SPANISH_STYLE_AND_ENGLISH);
    let scales = scales.filter(|(part, _)| matches!(part, Part::Hundred | Part::Thousand | Part::Mil));
    let without_linker = [Some(key), key.strip_suffix("ng"), key.strip_suffix('g')];
    // "Limangraan" is another spelling of a listed word, so it is asked.
    let mut scales = scales
        .flat_map(|(_, words)| *words)
        .filter(|scale| !matches!(**scale, "daan" | "raan"));
    scales.find_map(|scale| {
        let number = without_linker
            .iter()
            .flatten()
            .find_map(|key| key.strip_suffix(scale))?;
        let number = [Some(number), number.strip_suffix("na"), number.strip_suffix('n')]
            .into_iter()
            .flatten()
            .find_map(number_word)?;
        Some([number, number_word(scale)?])
    })
}

/// On no list a word with such an end is asked, also alone.
fn ends_with_a_scale(key: &str) -> bool {
    is_with_a_linker(key, |key| {
        ["libo", "daan", "raan"].iter().any(|scale| key.ends_with(scale))
    })
}

fn number_word(key: &str) -> Option<NumberWord> {
    let in_list = |list: NumberList, key: &str| {
        let line = list.iter().find(|(_, words)| words.contains(&key));
        line.map(|(part, _)| *part)
    };
    // The linker: "limang", "libong", "limandaang" and "kinseng".
    let without_linker = [Some(key), key.strip_suffix("ng"), key.strip_suffix('g')];
    let find_in = |list: NumberList| without_linker.iter().flatten().find_map(|key| in_list(list, key));
    let tagalog = find_in(TAGALOG);
    let part = tagalog
        .or_else(|| find_in(SPANISH_STYLE_AND_ENGLISH))
        .or_else(|| signals::is_plural_of_a_number(key).then_some(Part::Loose))?;
    Some(NumberWord {
        part,
        is_tagalog: tagalog.is_some(),
    })
}

fn listed_number_words() -> impl Iterator<Item = &'static str> {
    let lists = TAGALOG.iter().chain(SPANISH_STYLE_AND_ENGLISH);
    lists.flat_map(|(_, words)| words.iter().copied())
}

/// Parts of a number word that are also words of every day.
const PARTS_OF_EVERY_DAY: [&str; 7] = ["do", "na", "sam", "san", "to", "yon", "lion"];

/// What is left of each listed number word without another one at its end or at its start, such as "disi", "labing" and
/// "teen". Written apart, as in "disi otso", it changes the word beside it.
static PARTS_OF_NUMBER_WORDS: LazyLock<HashSet<&'static str>> = LazyLock::new(|| {
    let rest = |word: &'static str| {
        let others = listed_number_words().filter(move |other| *other != word);
        others.flat_map(move |other| [word.strip_suffix(other), word.strip_prefix(other)])
    };
    let parts = listed_number_words().flat_map(rest).flatten();
    parts
        .filter(|part| part.len() > 1 && !PARTS_OF_EVERY_DAY.contains(part) && number_word(part).is_none())
        .collect()
});

fn is_like_a_number(key: &str) -> bool {
    const ENDS: [&str; 12] = [
        "daan", "daang", "raan", "raang", "libo", "libong", "ampu", "ampung", "umpu", "umpung", "yentos", "ientos",
    ];
    // Words of every day that are one letter away from a number.
    const OTHERS: [&str; 20] = [
        "renta",
        "benta",
        "venta",
        "kwenta",
        "kuwenta",
        "thirsty",
        "kwarto",
        "kuwarto",
        "kwadro",
        "kuwadro",
        "nakaraan",
        "nakaraang",
        "shampu",
        "asiento",
        "mighty",
        "weighty",
        "bullion",
        "pinagdaanan",
        "daraan",
        "daraang",
    ];
    // The verbs that can have "n't".
    const ENGLISH_VERBS: [&str; 14] = [
        "do", "did", "does", "ca", "wo", "is", "was", "were", "are", "has", "have", "had", "could", "would",
    ];
    if number_words(key).is_some() || OTHERS.contains(&key) {
        return false;
    }
    let is_english_not = key
        .strip_suffix("n't")
        .is_some_and(|verb| ENGLISH_VERBS.contains(&verb));
    let has_a_joint = (key.ends_with("'t") && !is_english_not) || key.ends_with("'y");
    has_a_joint
        || PARTS_OF_NUMBER_WORDS.contains(key)
        || ENDS.iter().any(|end| key.len() > end.len() && key.ends_with(end))
        || listed_number_words().any(|word| is_near(key, word))
}

fn is_near(key: &str, word: &str) -> bool {
    let most = match word.len() {
        0..6 => return false,
        6..9 => 1,
        _ => 2,
    };
    has_two_letters_swapped(key, word) || differ_by_at_most(key, word, most)
}

/// A word that is nearly a scale, such as "tousand", "hunderd" and "libu". It is only asked about after a number.
fn is_nearly_a_scale(key: &str) -> bool {
    /// Each with how many of its letters can differ.
    const SCALES: [(&str, usize); 10] = [
        ("libo", 1),
        ("daan", 1),
        ("raan", 1),
        ("thou", 1),
        ("tawsan", 1),
        ("tausan", 1),
        ("milyon", 1),
        ("million", 1),
        ("thousand", 2),
        ("hundred", 2),
    ];
    // A book is one letter away from a thousand.
    key != "libro"
        && number_words(key).is_none()
        && SCALES.iter().any(|(scale, most)| differ_by_at_most(key, scale, *most))
}

fn differ_by_at_most(key: &str, word: &str, most: usize) -> bool {
    if key.len().abs_diff(word.len()) > 2 * most {
        return false;
    }
    let word: Vec<char> = word.chars().collect();
    let mut costs: Vec<usize> = (0..=word.len()).collect();
    for (row, letter) in key.chars().enumerate() {
        let mut diagonal = costs[0];
        costs[0] = row + 1;
        for (column, other) in word.iter().enumerate() {
            let changed = diagonal + usize::from(letter != *other);
            diagonal = costs[column + 1];
            costs[column + 1] = changed.min(diagonal + 1).min(costs[column] + 1);
        }
    }
    costs[word.len()] <= most
}

fn has_two_letters_swapped(key: &str, word: &str) -> bool {
    let changed: Vec<(usize, char, char)> = key
        .chars()
        .zip(word.chars())
        .enumerate()
        .filter(|(_, (letter, other))| letter != other)
        .map(|(position, (letter, other))| (position, letter, other))
        .take(3)
        .collect();
    let is_swapped = match changed.as_slice() {
        [(first, a, b), (second, c, d)] => second - first == 1 && a == d && b == c,
        _ => false,
    };
    key.len() == word.len() && is_swapped
}

/// Whether a word is in a list, also with the linker of Tagalog: "sentimong" is "sentimo".
fn is_with_a_linker(key: &str, is_listed: impl Fn(&str) -> bool) -> bool {
    let without = [key.strip_suffix("ng"), key.strip_suffix('g')];
    is_listed(key) || without.into_iter().flatten().any(|key| key.len() > 2 && is_listed(key))
}

/// A word that says that the number beside it is money.
fn is_money_word(key: &str) -> bool {
    key == "php" || is_money_word_after_its_number(key)
}

/// "90 pesos", and also at the end of a longer word, such as "singkwentapesos". "Php" stands on both sides.
fn is_money_word_after_its_number(key: &str) -> bool {
    ["peso", "pesos", "piso", "pisos", "pisong"]
        .iter()
        .any(|end| key.ends_with(end))
}

fn is_percent_word(key: &str) -> bool {
    matches!(key, "percent" | "porsyento" | "porsiyento")
}

/// A measure, or a thing or a person that is counted. It can also name a cost, as in "GCash 50 washer 300".
fn is_counted(key: &str) -> bool {
    is_measure(key)
        || can_name_a_cost(key)
        || is_with_a_linker(key, |key| {
            matches!(
                key,
                "sasakyan"
                    | "car"
                    | "cars"
                    | "kotse"
                    | "van"
                    | "vans"
                    | "suv"
                    | "motor"
                    | "motorcycle"
                    | "motorcycles"
                    | "plato"
                    | "plates"
                    | "balde"
            )
        })
}

/// The units that something is counted in, each with all its spellings.
const UNITS: [(&str, &[&str]); 25] = [
    (
        "kilo",
        &["kilo", "kilos", "kg", "kgs", "kilogram", "kilograms", "kilogramo"],
    ),
    ("gram", &["gramo", "gram", "grams", "g"]),
    ("liter", &["litro", "liter", "liters", "litre", "litres", "l"]),
    ("ml", &["ml"]),
    ("mg", &["mg"]),
    ("cm", &["cm"]),
    ("mm", &["mm"]),
    ("piece", &["piraso", "piece", "pieces", "pc", "pcs"]),
    ("dozen", &["dosena", "dosenas", "dozen", "dozens"]),
    ("box", &["box", "boxes"]),
    ("bag", &["bag", "bags"]),
    ("pack", &["pack", "packs"]),
    ("gallon", &["galon", "galons", "gallon", "gallons"]),
    ("sack", &["sako", "sakos", "sack", "sacks"]),
    ("tray", &["tray", "trays"]),
    ("bottle", &["bote", "botes", "bottle", "bottles"]),
    ("can", &["lata", "latas"]),
    ("case", &["case", "cases"]),
    ("bundle", &["bundle", "bundles"]),
    ("time", &["beses"]),
    ("minute", &["minuto", "minute", "minutes", "mins"]),
    ("hour", &["oras", "hour", "hours", "hrs"]),
    ("day", &["day", "days"]),
    ("week", &["week", "weeks"]),
    ("month", &["month", "months"]),
];

fn listed_unit(key: &str) -> Option<&'static str> {
    let is_it = |spellings: &[&str]| is_with_a_linker(key, |key| spellings.contains(&key));
    let line = UNITS.iter().find(|(_, spellings)| is_it(spellings));
    line.map(|(unit, _)| *unit)
}

/// It can be bought too, so "50 box 200" has two prices or a count and a price.
fn is_container(key: &str) -> bool {
    matches!(
        listed_unit(key),
        Some("box" | "bag" | "pack" | "gallon" | "sack" | "tray" | "bottle" | "can" | "case" | "bundle")
    )
}

fn is_measure(key: &str) -> bool {
    listed_unit(key).is_some() && !has_a_second_meaning(key)
}

/// A person or an order: it can also name a cost, so only a linker makes a sure count of the number before it.
fn can_name_a_cost(key: &str) -> bool {
    is_with_a_linker(key, |key| {
        matches!(
            key,
            "washer"
                | "washers"
                | "helper"
                | "helpers"
                | "driver"
                | "drivers"
                | "boy"
                | "boys"
                | "tao"
                | "people"
                | "staff"
                | "crew"
                | "customer"
                | "customers"
                | "order"
                | "orders"
        )
    })
}

/// The unit of a count or of a price, the same for all its spellings.
fn unit(key: &str) -> &str {
    match key {
        "people" => "tao",
        _ => listed_unit(key).unwrap_or_else(|| key.strip_suffix('s').unwrap_or(key)),
    }
}

/// Too small for a price of its own: nobody says what one gram costs.
fn is_a_small_unit(unit: &str) -> bool {
    matches!(unit, "gram" | "ml" | "mg" | "cm" | "mm")
}

/// A word that is counted and has a second meaning, such as Sunday or sun. By itself it makes no count.
fn has_a_second_meaning(key: &str) -> bool {
    is_with_a_linker(key, |key| {
        matches!(
            key,
            "linggo" | "araw" | "buwan" | "piraso" | "day" | "week" | "month" | "hour"
        )
    })
}

/// A word that joins a count to what stands before it, so that the number is not the amount of that word.
fn links_a_count(key: &str) -> bool {
    matches!(
        key,
        "at" | "and"
            | "sa"
            | "ng"
            | "nang"
            | "ang"
            | "may"
            | "mga"
            | "the"
            | "for"
            | "to"
            | "with"
            | "had"
            | "washed"
            | "sold"
            | "bought"
            | "bumili"
            | "naghugas"
            | "nahugasan"
    )
}

/// The months with their spellings. Each has a short form too: see `is_any_month`.
const MONTHS: [&[&str]; 12] = [
    &["january", "enero"],
    &["february", "pebrero"],
    &["march", "marso"],
    &["april", "abril"],
    &["may", "mayo"],
    &["june", "hunyo"],
    &["july", "hulyo"],
    &["august", "agosto"],
    &["september", "sept", "setyembre", "septyembre"],
    &["october", "oktubre"],
    &["november", "nobyembre"],
    &["december", "disyembre"],
];

/// A month, also by its first three letters. A point can follow each of them.
fn is_any_month(key: &str) -> bool {
    let is_it = |month: &&str| *month == key || (key.len() == 3 && month.starts_with(key));
    MONTHS.iter().flat_map(|months| *months).any(is_it)
}

/// A month that is no name of a person and no other word, as in "utang ni Jun 20", "may 20 sa kaha" and "3 set".
fn is_month(key: &str) -> bool {
    const OTHER_WORDS: [&str; 10] = ["jan", "mar", "april", "may", "mayo", "june", "jun", "ago", "set", "dis"];
    is_any_month(key) && !OTHER_WORDS.contains(&key)
}

fn is_part_of_the_day(key: &str) -> bool {
    matches!(key, "umaga" | "tanghali" | "hapon" | "gabi" | "madaling")
}

#[cfg(test)]
mod tests {
    use super::numbers::{Cut, NotMoney, Reading, cut};
    use super::slip::Lists;
    use super::*;

    fn read(text: &str) -> Cut {
        let lists = Lists {
            accounts: Vec::new(),
            people: Vec::new(),
            places: Vec::new(),
        };
        cut(text, &lists).expect("a short text")
    }

    fn readings(text: &str) -> Vec<Reading> {
        read(text).numbers().map(|number| number.reading.clone()).collect()
    }

    fn is_asked(reading: &Reading) -> bool {
        match reading {
            Reading::Choose(_) | Reading::Apart { .. } | Reading::Ask(_) => true,
            Reading::One(_) | Reading::NotMoney(_) | Reading::Weak(_) => false,
        }
    }

    #[test]
    fn every_month_and_its_short_form_is_a_date_with_and_without_a_point() {
        let date = Reading::NotMoney(NotMoney::Date);
        for month in MONTHS.iter().flat_map(|months| *months) {
            for spelling in [*month, &month[..3]] {
                for point in ["", "."] {
                    let text = format!("{spelling}{point} 18, 2027");
                    assert_eq!(readings(&text), [date.clone(), date.clone()], "{text}");
                    let text = format!("{spelling}{point} 18");
                    let [day] = &readings(&text)[..] else { panic!("{text}") };
                    assert!(*day == date || (is_asked(day) && !is_month(spelling)), "{text}");
                }
            }
        }
    }

    #[test]
    fn every_spelling_of_a_unit_is_counted() {
        for spelling in UNITS.iter().flat_map(|(_, spellings)| *spellings) {
            let text = format!("yelo 3 {spelling} 250");
            let count = &readings(&text)[0];
            let is_sure = *count == Reading::NotMoney(NotMoney::Count);
            let can_be_asked = has_a_second_meaning(spelling) || is_container(spelling);
            assert!(is_sure || (is_asked(count) && can_be_asked), "{text}");
        }
    }

    #[test]
    fn every_number_word_with_its_linker_is_a_number() {
        for word in listed_number_words() {
            let linker = if word.ends_with(['a', 'e', 'i', 'o', 'u']) {
                "ng"
            } else if word.ends_with('n') {
                "g"
            } else {
                continue;
            };
            let linked = format!("{word}{linker}");
            // "Daang" alone is a road.
            let is_a_road = matches!(word, "daan" | "raan");
            for (before, after) in [
                ("", " piso"),
                ("yelo 90, ", " pamasahe"),
                ("yelo ", ""),
                ("", " washer"),
            ] {
                if is_a_road && after != " piso" {
                    continue;
                }
                let text = format!("{before}{linked}{after}");
                let cut = read(&text);
                assert!(cut.numbers().any(|number| number.shown() == linked), "{text}");
            }
            let (plain, linked) = (format!("{word} piso"), format!("{linked} piso"));
            assert_eq!(readings(&plain), readings(&linked), "{linked}");
        }
    }

    #[test]
    fn every_number_word_joined_to_a_scale_is_a_number() {
        let words_of = |is_it: fn(Part) -> bool| {
            let lists = TAGALOG.iter().chain(SPANISH_STYLE_AND_ENGLISH);
            lists
                .filter(move |(part, _)| is_it(*part))
                .flat_map(|(_, words)| *words)
        };
        for number in words_of(|part| matches!(part, Part::Unit(_) | Part::Teen(_) | Part::Tens(_))) {
            for scale in words_of(|part| matches!(part, Part::Hundred | Part::Thousand | Part::Mil)) {
                for linker in ["", "ng", "g", "na", "n"] {
                    let joined = format!("{number}{linker}{scale}");
                    for text in [
                        joined.clone(),
                        format!("kaha 3,270, palengke {joined}"),
                        format!("{joined} sa kaha"),
                    ] {
                        let cut = read(&text);
                        assert!(cut.numbers().any(|number| number.shown() == joined), "{text}");
                    }
                    if *scale == "libo" {
                        let apart = readings(&format!("{number} libo"));
                        assert!(readings(&joined) == apart || *number == "isa", "{joined}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_number_word_written_in_two_is_the_same_number_or_asked() {
        for word in listed_number_words() {
            for at in 2..word.len() - 1 {
                let (first, second) = word.split_at(at);
                let has_no_number = number_word(first).is_none() && number_word(second).is_none();
                // "Mil yon" is a thousand of that.
                if has_no_number || PARTS_OF_EVERY_DAY.contains(&second) {
                    continue;
                }
                let whole = readings(word);
                for frame in ["", "yelo "] {
                    let text = format!("{frame}{first} {second}");
                    let parts = readings(&text);
                    let is_right = parts == whole || parts.iter().all(is_asked);
                    assert!(is_right, "{text} {parts:?}");
                }
            }
        }
    }
}
