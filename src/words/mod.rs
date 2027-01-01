//! Reads a sentence about an evening. Pure code: text goes in, and numbers with names and a checked answer come out.
//! This file holds the words of languages, not of countries.

pub mod forms;
pub mod numbers;
mod said;
mod signals;
pub mod slip;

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

/// A word that our code never adds up.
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
    (
        Part::Loose,
        &["kalahati", "milyon", "bilyon", "labing", "labin", "labim", "pu", "napu"],
    ),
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

fn number_word(key: &str) -> Option<NumberWord> {
    let in_list = |list: NumberList, key: &str| {
        let line = list.iter().find(|(_, words)| words.contains(&key));
        line.map(|(part, _)| *part)
    };
    // The linker: "limang", "libong", "limandaang".
    let without_linker = [Some(key), key.strip_suffix("ng"), key.strip_suffix('g')];
    let tagalog = without_linker
        .into_iter()
        .flatten()
        .find_map(|key| in_list(TAGALOG, key));
    let part = tagalog
        .or_else(|| in_list(SPANISH_STYLE_AND_ENGLISH, key))
        .or_else(|| signals::is_plural_of_a_number(key).then_some(Part::Loose))?;
    Some(NumberWord {
        part,
        is_tagalog: tagalog.is_some(),
    })
}

/// Whether a word that no list knows looks like a number with another spelling.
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
    let lists = TAGALOG.iter().chain(SPANISH_STYLE_AND_ENGLISH);
    has_a_joint
        || ENDS.iter().any(|end| key.len() > end.len() && key.ends_with(end))
        || lists.flat_map(|(_, words)| *words).any(|word| is_near(key, word))
}

/// Whether two words differ in one letter, or in two when they are long. A short word is near too many others.
fn is_near(key: &str, word: &str) -> bool {
    let most = match word.len() {
        0..6 => return false,
        6..9 => 1,
        _ => 2,
    };
    if key.len().abs_diff(word.len()) > 2 * most {
        return false;
    }
    if has_two_letters_swapped(key, word) {
        return true;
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

/// A word that says that the number beside it is money.
fn is_money_word(key: &str) -> bool {
    // Also at the end of a longer word, such as "singkwentapesos".
    key == "php"
        || ["peso", "pesos", "piso", "pisos", "pisong"]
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
        || matches!(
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
                | "bote"
                | "bottles"
                | "sako"
                | "sacks"
                | "balde"
                | "tray"
                | "trays"
        )
}

fn is_measure(key: &str) -> bool {
    matches!(
        key,
        "kilo"
            | "kilos"
            | "kg"
            | "kgs"
            | "g"
            | "gramo"
            | "grams"
            | "litro"
            | "liter"
            | "liters"
            | "litre"
            | "litres"
            | "ml"
            | "mg"
            | "cm"
            | "mm"
            | "l"
            | "pc"
            | "pcs"
            | "pieces"
            | "dosena"
            | "dozen"
            | "beses"
            | "days"
            | "oras"
            | "hours"
            | "hrs"
            | "minuto"
            | "minutes"
            | "mins"
            | "weeks"
            | "months"
    )
}

/// A person or an order: it can also name a cost, so only a linker makes a sure count of the number before it.
fn can_name_a_cost(key: &str) -> bool {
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
}

/// The unit of a count or of a price, the same for all its spellings.
fn unit(key: &str) -> &str {
    match key {
        "kilo" | "kilos" | "kg" | "kgs" => "kilo",
        "litro" | "liter" | "liters" | "litre" | "litres" | "l" => "liter",
        "pc" | "pcs" | "pieces" | "piece" | "piraso" => "piece",
        "g" | "gramo" | "gram" | "grams" => "gram",
        "people" => "tao",
        "boxes" => "box",
        _ => key.strip_suffix('s').unwrap_or(key),
    }
}

/// Too small for a price of its own: nobody says what one gram costs.
fn is_a_small_unit(unit: &str) -> bool {
    matches!(unit, "gram" | "ml" | "mg" | "cm" | "mm")
}

/// A word that is counted and has a second meaning, such as Sunday or sun. By itself it makes no count.
fn has_a_second_meaning(key: &str) -> bool {
    matches!(
        key,
        "linggo" | "araw" | "buwan" | "piraso" | "day" | "week" | "month" | "hour"
    )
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

fn is_month(key: &str) -> bool {
    matches!(
        key,
        "january"
            | "february"
            | "march"
            | "july"
            | "august"
            | "september"
            | "october"
            | "november"
            | "december"
            | "feb"
            | "apr"
            | "jul"
            | "aug"
            | "sep"
            | "sept"
            | "oct"
            | "nov"
            | "dec"
            | "enero"
            | "pebrero"
            | "marso"
            | "abril"
            | "hunyo"
            | "hulyo"
            | "agosto"
            | "setyembre"
            | "oktubre"
            | "nobyembre"
            | "disyembre"
    )
}

/// A month that is also a name of a person or another word, as in "utang ni Jun 20" and "may 20 sa kaha".
fn is_month_or_another_word(key: &str) -> bool {
    matches!(key, "jan" | "mar" | "april" | "may" | "mayo" | "june" | "jun")
}

fn is_any_month(key: &str) -> bool {
    is_month(key) || is_month_or_another_word(key)
}

/// A short form of a month that a point can follow.
fn is_short_month(key: &str) -> bool {
    matches!(
        key,
        "jan" | "feb" | "mar" | "apr" | "aug" | "sep" | "sept" | "oct" | "nov" | "dec"
    )
}

fn is_part_of_the_day(key: &str) -> bool {
    matches!(key, "umaga" | "tanghali" | "hapon" | "gabi" | "madaling")
}
