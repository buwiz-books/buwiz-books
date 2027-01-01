//! The words and signs that change what a number means, in families. A signal never passes silently: a number with one in
//! its part of the sentence has a form of the tables in docs/plans/blueprint/steps/step-1.md, or it is asked.

use super::{is_money_word, number_words};

/// Words that stand between a signal and its number without a meaning of their own.
pub(super) fn is_filler(key: &str) -> bool {
    matches!(key, "po" | "na" | "ng" | "nang" | "lang")
}

/// How an amount for each is said, by the side where the amount stands.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Each {
    /// "@ 250" and "tig 400".
    AmountAfter,
    /// "400 each" and "250/kilo".
    AmountBefore,
    /// "400 bawat washer" and "bawat washer 400".
    EitherSide,
}

pub(super) fn each_word(key: &str) -> Option<Each> {
    match key {
        "x" | "times" => Some(Each::AmountAfter),
        "each" | "apiece" => Some(Each::AmountBefore),
        "per" | "kada" | "bawat" => Some(Each::EitherSide),
        _ => is_tig(key).then_some(Each::AmountAfter),
    }
}

/// "Tig", "tig-isa", "tiglimandaan" and "tiglilima", and not "tigas".
fn is_tig(key: &str) -> bool {
    let Some(number) = key.strip_prefix("tig") else {
        return false;
    };
    let once = [1, 2].into_iter().find_map(|length| {
        let (first, rest) = (number.get(..length)?, number.get(length..)?);
        rest.starts_with(first).then_some(rest)
    });
    let is_number = |number: &str| number_words(number).is_some();
    number.is_empty() || number.starts_with('-') || is_number(number) || once.is_some_and(is_number)
}

pub(super) fn each_sign(sign: char) -> Option<Each> {
    match sign {
        '@' | '*' => Some(Each::AmountAfter),
        '/' => Some(Each::AmountBefore),
        _ => None,
    }
}

/// A sign of the Unicode category for currencies, except the peso sign.
pub(super) fn is_other_money_sign(sign: char) -> bool {
    matches!(
        sign,
        '$' | '\u{A2}'..='\u{A5}'
            | '\u{58F}'
            | '\u{60B}'
            | '\u{7FE}'..='\u{7FF}'
            | '\u{9F2}'..='\u{9F3}'
            | '\u{9FB}'
            | '\u{AF1}'
            | '\u{BF9}'
            | '\u{E3F}'
            | '\u{17DB}'
            | '\u{20A0}'..='\u{20B0}'
            | '\u{20B2}'..='\u{20CF}'
            | '\u{A838}'
            | '\u{FDFC}'
            | '\u{FE69}'
            | '\u{FFE0}'..='\u{FFE1}'
            | '\u{FFE5}'..='\u{FFE6}'
            | '\u{11FDD}'..='\u{11FE0}'
            | '\u{1E2FF}'
            | '\u{1ECB0}'
    )
}

pub(super) fn is_other_money(key: &str) -> bool {
    matches!(
        key,
        "dolyar"
            | "dolyares"
            | "dollar"
            | "dollars"
            | "usd"
            | "euro"
            | "euros"
            | "yen"
            | "yuan"
            | "won"
            | "baht"
            | "rupee"
            | "rupees"
            | "pound"
            | "pounds"
            | "riyal"
            | "riyals"
            | "dirham"
            | "dirhams"
            | "ringgit"
            | "dong"
    )
}

/// The codes of ISO 4217 without the peso, and without the ones that are also words or names of every day, such as ANG,
/// ALL, TOP and RON. Those are a code only when they touch a number.
const CODES: [&str; 7] = [
    "AED AFN AMD AOA ARS AUD AWG AZN BBD BDT BGN BHD BIF BMD BND BOV BRL BSD BTN BWP BYN BZD CAD CDF CHF CHW",
    "CLF CLP CNY CRC CUC CVE CZK DJF DKK DOP DZD EGP ERN ETB EUR FJD FKP GBP GHS GIP GMD GNF GTQ GYD HKD HNL",
    "HRK HTG HUF IDR ILS INR IQD IRR ISK JMD JOD JPY KES KHR KMF KPW KRW KWD KYD KZT LAK LBP LKR LRD LSL LYD",
    "MDL MKD MMK MNT MRU MUR MVR MWK MXN MXV MYR MZN NAD NGN NIO NOK NPR NZD OMR PAB PGK PKR PLN PYG QAR RSD",
    "RWF SAR SBD SCR SDG SEK SGD SHP SLE SLL SRD SSP STN SVC SYP SZL THB TJS TMT TND TTD TWD TZS UAH UGX USD",
    "USN UYI UYU UYW UZS VED VES VND VUV WST XAF XAG XAU XBA XBB XBC XBD XCD XCG XDR XOF XPD XPF XPT XSU XTS",
    "XUA XXX YER ZAR ZMW ZWG ZWL",
];

/// A code in capitals. In small letters it is a code only when it touches a number, and then no number is read.
pub(super) fn is_other_money_code(typed: &str) -> bool {
    typed.len() == 3 && CODES.iter().any(|line| line.split(' ').any(|code| code == typed))
}

/// A word that makes another amount of the number: a part of the money, more of it, or less.
pub(super) fn changes_the_number(key: &str) -> bool {
    matches!(
        key,
        "centavo" | "centavos" | "sentimo" | "sentimos" | "cent" | "cents" | "grand" | "k" | "m" | "minus" | "less"
    )
}

/// The families of "bayad", "pay", "utang", "owe", "singil" and "collect", and of money that is taken or given back.
///
/// Decided: a Tagalog root is found inside a word, because its parts stand around it, as in "sisingilin" and "pinambayad".
pub(super) fn is_about_paying(key: &str) -> bool {
    const ROOTS: [&str; 8] = ["bayad", "bayar", "nayar", "utang", "ingil", "collect", "olekt", "paid"];
    const PAY_AND_OWE: [&str; 39] = [
        "pay",
        "pays",
        "paying",
        "payer",
        "payers",
        "payee",
        "payees",
        "payable",
        "payables",
        "payment",
        "payments",
        "payout",
        "payouts",
        "payoff",
        "payback",
        "paycheck",
        "payday",
        "payroll",
        "payslip",
        "pay-in",
        "pay-out",
        "pay-off",
        "repay",
        "repays",
        "repaying",
        "repayment",
        "prepay",
        "prepayment",
        "overpay",
        "overpayment",
        "underpay",
        "nonpayment",
        "owe",
        "owes",
        "owed",
        "owing",
        "iou",
        "due",
        "dues",
    ];
    let is_taken = matches!(
        key,
        "took"
            | "take"
            | "taken"
            | "kinuha"
            | "kumuha"
            | "kunin"
            | "nakuha"
            | "kukunin"
            | "binalik"
            | "ibinalik"
            | "ibalik"
            | "nagbalik"
            | "isinauli"
            | "sinauli"
            | "returned"
            | "refund"
            | "refunded"
    );
    is_taken || PAY_AND_OWE.contains(&key) || ROOTS.iter().any(|part| key.contains(part))
}

/// A word that takes back what was said. "Ay" and the words for "no" need more than the word.
pub(super) fn is_correcting(key: &str) -> bool {
    matches!(
        key,
        "mali"
            | "nagkamali"
            | "pala"
            | "mean"
            | "meant"
            | "este"
            | "correction"
            | "wrong"
            | "oops"
            | "scratch"
            | "undo"
            | "cancel"
            | "cancelled"
            | "canceled"
            | "kansela"
            | "instead"
            | "imbes"
            | "naging"
            | "or"
    )
}

/// An arrow between two numbers means that the second one takes the place of the first. "->" and "=>" end with their sign.
pub(super) fn is_arrow(sign: char) -> bool {
    matches!(
        sign,
        '<' | '>' | '\u{2190}'..='\u{21FF}' | '\u{2794}' | '\u{2798}'..='\u{27AF}' | '\u{27F0}'..='\u{27FF}'
            | '\u{2900}'..='\u{297F}' | '\u{2B00}'..='\u{2B11}'
    )
}

pub(super) fn is_arrow_to_the_right(sign: char) -> bool {
    matches!(sign, '→' | '⇒' | '⟶' | '⟹' | '➔' | '➜' | '➝' | '➞' | '➡')
}

/// The words for "no". The last letters of "isn't" can stand without the apostrophe.
pub(super) fn is_no(key: &str) -> bool {
    const BEFORE_NT: [&str; 17] = [
        "is", "are", "was", "were", "do", "does", "did", "has", "have", "had", "wo", "ca", "could", "would", "should",
        "ai", "must",
    ];
    let is_short = key.strip_suffix("nt").is_some_and(|start| BEFORE_NT.contains(&start));
    is_short
        || key.ends_with("n't")
        || matches!(
            key,
            "hindi"
                | "di"
                | "no"
                | "not"
                | "never"
                | "none"
                | "nothing"
                | "cannot"
                | "without"
                | "wala"
                | "walang"
                | "walay"
                | "wla"
                | "hndi"
                | "nope"
        )
}

/// Words that say that it did not happen, or that nobody is sure.
pub(super) fn is_doubt(key: &str) -> bool {
    matches!(
        key,
        "kung"
            | "pag"
            | "kapag"
            | "if"
            | "when"
            | "dapat"
            | "sana"
            | "should"
            | "baka"
            | "maybe"
            | "siguro"
            | "parang"
            | "yata"
            | "ata"
            | "daw"
            | "raw"
            | "nobody"
            | "ayaw"
            | "huwag"
    )
}

/// An order to the app.
pub(super) fn is_order(key: &str) -> bool {
    matches!(
        key,
        "save"
            | "saved"
            | "saves"
            | "saving"
            | "isave"
            | "i-save"
            | "isasave"
            | "i-sasave"
            | "ise-save"
            | "pakisave"
            | "paki-save"
            | "nagsave"
            | "nag-save"
            | "magsave"
            | "mag-save"
            | "nasave"
            | "na-save"
            | "masave"
            | "ma-save"
            | "close"
            | "i-close"
            | "iclose"
            | "isara"
            | "i-sara"
            | "pakisara"
            | "record"
            | "i-record"
            | "irecord"
            | "itala"
    )
}

/// Whether a point after this word can belong to the word, as in "Mr. Cruz" and "Sto. Niño".
///
/// Decided: every short word with a capital counts, because titles and initials have no end. The price is a question
/// when a sentence ends with a short name.
pub(super) fn takes_a_point(typed: &str) -> bool {
    const SHORT: [&str; 17] = [
        "mr", "mrs", "ms", "dr", "gng", "g", "bb", "jr", "sr", "st", "sta", "sto", "no", "blk", "brgy", "co", "inc",
    ];
    let has_a_capital = typed.chars().next().is_some_and(char::is_uppercase);
    (has_a_capital && typed.chars().take(5).count() <= 4) || SHORT.contains(&typed.to_lowercase().as_str())
}

/// "Fifties" and "thousands": more than one of a number, and nobody says how many.
pub(super) fn is_plural_of_a_number(key: &str) -> bool {
    let one = [
        key.strip_suffix("ies").map(|start| format!("{start}y")),
        key.strip_suffix("es").map(str::to_string),
        key.strip_suffix('s').map(str::to_string),
    ];
    // A dose is no twelve.
    key != "doses"
        && !is_money_word(key)
        && one
            .into_iter()
            .flatten()
            .any(|one| one.len() > 2 && !one.ends_with('s') && number_words(&one).is_some())
}
