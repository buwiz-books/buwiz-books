//! Reads a sentence about an evening. Pure code: text goes in, and numbers with names and a checked answer come out.
//! This file holds the words of languages, not of countries.

pub mod numbers;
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

/// The parts in one word, such as "libo't" or "twenty-five".
fn number_words(key: &str) -> Option<Vec<NumberWord>> {
    if let Some(number) = key.strip_suffix("'t") {
        let mut words = number_words(number)?;
        words.push(NumberWord {
            part: Part::At,
            is_tagalog: true,
        });
        return Some(words);
    }
    if let Some(word) = number_word(&key.replace('-', "")) {
        return Some(vec![word]);
    }
    key.split('-').map(number_word).collect()
}

fn number_word(key: &str) -> Option<NumberWord> {
    let tagalog = tagalog(key).or_else(|| tagalog(key.strip_suffix("ng")?));
    let is_tagalog = tagalog.is_some();
    let part = tagalog.or_else(|| spanish_style(key)).or_else(|| english(key))?;
    Some(NumberWord { part, is_tagalog })
}

fn tagalog(key: &str) -> Option<Part> {
    Some(match key {
        "isa" => Part::Unit(1),
        "dalawa" => Part::Unit(2),
        "tatlo" => Part::Unit(3),
        "apat" => Part::Unit(4),
        "lima" => Part::Unit(5),
        "anim" => Part::Unit(6),
        "pito" => Part::Unit(7),
        "walo" => Part::Unit(8),
        "siyam" => Part::Unit(9),
        "sampu" => Part::Teen(10),
        "labingisa" | "labinisa" => Part::Teen(11),
        "labindalawa" | "labingdalawa" => Part::Teen(12),
        "labintatlo" | "labingtatlo" => Part::Teen(13),
        "labingapat" | "labinapat" => Part::Teen(14),
        "labinlima" | "labinglima" => Part::Teen(15),
        "labinganim" | "labinanim" => Part::Teen(16),
        "labimpito" | "labingpito" => Part::Teen(17),
        "labingwalo" | "labinwalo" => Part::Teen(18),
        "labinsiyam" | "labingsiyam" => Part::Teen(19),
        "dalawampu" => Part::Tens(20),
        "tatlumpu" | "tatlompu" => Part::Tens(30),
        "apatnapu" => Part::Tens(40),
        "limampu" => Part::Tens(50),
        "animnapu" => Part::Tens(60),
        "pitumpu" | "pitompu" => Part::Tens(70),
        "walumpu" | "walompu" => Part::Tens(80),
        "siyamnapu" => Part::Tens(90),
        "sandaan" | "isandaan" | "isangdaan" => Part::Hundreds(100),
        "dalawandaan" | "dalawangdaan" => Part::Hundreds(200),
        "tatlondaan" | "tatlongdaan" => Part::Hundreds(300),
        "apatnaraan" | "apatnadaan" => Part::Hundreds(400),
        "limandaan" | "limangdaan" => Part::Hundreds(500),
        "animnaraan" | "animnadaan" => Part::Hundreds(600),
        "pitondaan" | "pitongdaan" => Part::Hundreds(700),
        "walondaan" | "walongdaan" => Part::Hundreds(800),
        "siyamnaraan" | "siyamnadaan" => Part::Hundreds(900),
        "daan" | "raan" | "daang" | "raang" => Part::Hundred,
        "libo" => Part::Thousand,
        "sanlibo" | "isanlibo" | "isanglibo" => Part::OneThousand,
        "kalahati" | "milyon" | "labing" | "labin" | "labim" | "pu" | "napu" => Part::Loose,
        _ => return None,
    })
}

/// Spanish numbers, in the spelling of today and in the old one. "Once" and "dies" are left out: they are English words.
fn spanish_style(key: &str) -> Option<Part> {
    Some(match key {
        "uno" => Part::Unit(1),
        "dos" => Part::Unit(2),
        "tres" => Part::Unit(3),
        "kuwatro" | "kwatro" | "cuatro" => Part::Unit(4),
        "singko" | "sinko" | "cinco" => Part::Unit(5),
        "sais" | "seis" => Part::Unit(6),
        "siyete" | "syete" | "siete" => Part::Unit(7),
        "otso" | "ocho" => Part::Unit(8),
        "nuwebe" | "nwebe" | "nueve" => Part::Unit(9),
        "diyes" | "diez" => Part::Teen(10),
        "onse" => Part::Teen(11),
        "dose" | "doce" => Part::Teen(12),
        "trese" | "trece" => Part::Teen(13),
        "katorse" | "catorce" => Part::Teen(14),
        "kinse" | "quince" => Part::Teen(15),
        "disisais" | "dieciseis" => Part::Teen(16),
        "disisiyete" | "disisyete" | "diecisiete" => Part::Teen(17),
        "disiotso" | "dieciocho" => Part::Teen(18),
        "disinuwebe" | "disinwebe" | "diecinueve" => Part::Teen(19),
        "beynte" | "bente" | "baynte" | "veinte" => Part::Tens(20),
        "trenta" | "treinta" => Part::Tens(30),
        "kuwarenta" | "kwarenta" | "cuarenta" => Part::Tens(40),
        "singkwenta" | "singkuwenta" | "cincuenta" => Part::Tens(50),
        "sesenta" | "sisenta" => Part::Tens(60),
        "setenta" | "sitenta" => Part::Tens(70),
        "otsenta" | "ochenta" => Part::Tens(80),
        "nobenta" | "noventa" => Part::Tens(90),
        "siyento" | "syento" | "ciento" | "cien" => Part::Hundreds(100),
        "dosyentos" | "dosientos" | "doscientos" => Part::Hundreds(200),
        "tresyentos" | "tresientos" | "trescientos" => Part::Hundreds(300),
        "kuwatrosyentos" | "kwatrosyentos" | "cuatrocientos" => Part::Hundreds(400),
        "kinyentos" | "kinientos" | "quinientos" => Part::Hundreds(500),
        "saisyentos" | "seiscientos" => Part::Hundreds(600),
        "siyetesyentos" | "setecientos" => Part::Hundreds(700),
        "otsosyentos" | "ochocientos" => Part::Hundreds(800),
        "nuwebesyentos" | "novecientos" => Part::Hundreds(900),
        "siyentos" | "syentos" => Part::Hundred,
        "mil" => Part::Mil,
        "medya" | "sero" => Part::Loose,
        _ => return None,
    })
}

fn english(key: &str) -> Option<Part> {
    Some(match key {
        "one" => Part::Unit(1),
        "two" => Part::Unit(2),
        "three" => Part::Unit(3),
        "four" => Part::Unit(4),
        "five" => Part::Unit(5),
        "six" => Part::Unit(6),
        "seven" => Part::Unit(7),
        "eight" => Part::Unit(8),
        "nine" => Part::Unit(9),
        "ten" => Part::Teen(10),
        "eleven" => Part::Teen(11),
        "twelve" => Part::Teen(12),
        "thirteen" => Part::Teen(13),
        "fourteen" => Part::Teen(14),
        "fifteen" => Part::Teen(15),
        "sixteen" => Part::Teen(16),
        "seventeen" => Part::Teen(17),
        "eighteen" => Part::Teen(18),
        "nineteen" => Part::Teen(19),
        "twenty" => Part::Tens(20),
        "thirty" => Part::Tens(30),
        "forty" | "fourty" => Part::Tens(40),
        "fifty" => Part::Tens(50),
        "sixty" => Part::Tens(60),
        "seventy" => Part::Tens(70),
        "eighty" => Part::Tens(80),
        "ninety" => Part::Tens(90),
        "hundred" => Part::Hundred,
        "thousand" | "grand" => Part::Thousand,
        "half" | "million" | "zero" => Part::Loose,
        _ => return None,
    })
}

/// A word that says that the number before it is money.
fn is_money_word(key: &str) -> bool {
    matches!(key, "php" | "peso" | "pesos" | "piso")
}

/// A word that makes another amount of the number before it: a part of the money, another money, or more of it.
fn changes_the_number(key: &str) -> bool {
    matches!(
        key,
        "centavo" | "centavos" | "sentimo" | "sentimos" | "cent" | "cents" | "dollar" | "dollars" | "usd" | "k" | "m"
    )
}

fn is_percent_word(key: &str) -> bool {
    matches!(key, "percent" | "porsyento" | "porsiyento")
}

/// A unit that never names a cost.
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
            | "l"
            | "pc"
            | "pcs"
            | "piraso"
            | "pieces"
            | "dosena"
            | "dozen"
            | "beses"
            | "araw"
            | "days"
            | "oras"
            | "hours"
            | "hrs"
            | "minuto"
            | "minutes"
            | "mins"
            | "linggo"
            | "weeks"
            | "buwan"
            | "months"
    )
}

/// A thing or a person that is counted. It can also name a cost, as in "GCash 50 washer 300".
fn is_counted(key: &str) -> bool {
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
            | "washer"
            | "washers"
            | "helper"
            | "helpers"
            | "tao"
            | "people"
            | "customer"
            | "customers"
            | "order"
            | "orders"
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

/// A word that joins a count to what stands before it, so that the number is not the amount of that word.
fn links_a_count(key: &str) -> bool {
    matches!(
        key,
        "sa" | "ng" | "nang" | "ang" | "may" | "mga" | "the" | "for" | "to" | "with" | "had" | "washed" | "sold"
    )
}

fn is_each(key: &str) -> bool {
    matches!(key, "each" | "apiece" | "per" | "bawat" | "kada" | "tig")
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

fn is_part_of_the_day(key: &str) -> bool {
    matches!(key, "umaga" | "tanghali" | "hapon" | "gabi" | "madaling")
}
