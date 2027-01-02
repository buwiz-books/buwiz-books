//! The words and signs that change what a number means, in families. A signal never passes silently: a number with one in
//! its part of the sentence has a form of the tables in docs/plans/blueprint/steps/step-1.md, or it is asked.
//!
//! Decided: that every number is on the card once with the value that is written is guaranteed. These lists are best
//! effort: a word about the meaning that they do not know makes no question, and the person sees each number beside its
//! blank before Save. The lists grow with the sentences of real evenings.

use std::collections::HashSet;
use std::sync::LazyLock;

use super::forms::common_place;
use super::{has_a_second_meaning, is_any_month, is_counted, is_money_word, is_with_a_linker, number_words};

/// Words that stand between a signal and its number without a meaning of their own.
pub(super) fn is_filler(key: &str) -> bool {
    matches!(key, "po" | "na" | "ng" | "nang" | "lang")
}

/// Whether a word after a number leaves its amount as it is: a small word, a word that begins what the amount is for or
/// where it was, or a word that our lists know and ask about by themselves.
///
/// Decided: every other word at the end of a part makes a question, because it can be a part of the amount with another
/// spelling, as in "3 tousand". The price is a question for "500 yelo", where the amount comes first.
pub(super) fn leaves_the_number(key: &str, typed: &str) -> bool {
    const LINKS: [&str; 12] = [
        "sa", "galing", "from", "for", "by", "via", "si", "sina", "ni", "nina", "kay", "kina",
    ];
    LINKS.contains(&key) || common_place(key).is_some() || is_any_month(key) || has_its_own_meaning(key, typed)
}

/// A word that says something about a number beside it: a signal, a thing that is counted or a mark of a time.
pub(super) fn has_its_own_meaning(key: &str, typed: &str) -> bool {
    is_counted(key) || has_a_second_meaning(key) || matches!(key, "am" | "pm" | "o'clock") || is_a_signal(key, typed)
}

/// A small word that can stand between a number and its scale, as in "4 na raan" and "2 and a half thousand".
pub(super) fn joins_a_scale(key: &str) -> bool {
    is_filler(key) || matches!(key, "at" | "and" | "y" | "a" | "an")
}

/// Small words that say nothing about the number before them.
pub(super) fn is_harmless(key: &str) -> bool {
    is_filler(key)
        || matches!(
            key,
            "naman" | "daw" | "din" | "rin" | "cash" | "today" | "ngayon" | "kanina" | "kahapon"
        )
}

pub(super) fn is_a_signal(key: &str, typed: &str) -> bool {
    each_word(key).is_some()
        || changes_the_number(key)
        || is_other_money(key)
        || is_other_money_code(typed)
        || is_about_paying(key)
        || is_correcting(key)
        || is_no(key)
        || is_order(key)
        || is_doubt(key)
        || key == "ay"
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
        "each" | "apiece" | "ea" => Some(Each::AmountBefore),
        "per" | "kada" | "bawat" => Some(Each::EitherSide),
        _ => is_tig(key).then_some(Each::AmountAfter),
    }
}

/// What follows "tig", "tag" or "tagda" in a word.
pub(super) fn after_tig(key: &str) -> Option<&str> {
    ["tig", "tagda", "tag"].iter().find_map(|tig| {
        let number = key.strip_prefix(tig)?;
        (*tig != "tagda" || number.is_empty() || number.starts_with('-')).then_some(number)
    })
}

/// "Tig", "tig-isa", "tiglimandaan" and "tiglilima", and not "tigas" and "tag-ulan".
fn is_tig(key: &str) -> bool {
    let Some(number) = after_tig(key) else {
        return false;
    };
    let once = [1, 2].into_iter().find_map(|length| {
        let (first, rest) = (number.get(..length)?, number.get(length..)?);
        rest.starts_with(first).then_some(rest)
    });
    let is_number = |number: &str| number_words(number).is_some();
    let has_a_dash = key.starts_with("tig-") || number.strip_prefix('-').is_some_and(is_number);
    number.is_empty() || has_a_dash || is_number(number) || once.is_some_and(is_number)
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

/// The codes of ISO 4217 without the peso, each with the names of its money. A name that is also a word of every day, such
/// as "kina" and "gold", is left out, and so is "peso". So are the codes that are such a word or a name: ALL ANG BAM BOB CHE
/// COP COU CUP GEL KGS MAD MGA MOP PEN RON RUB SOS TOP TRY. Those are a code only when they touch a number.
pub const OTHER_MONEY: [(&str, &[&str]); 163] = [
    ("AED", &["dirham"]),
    ("AFN", &["afghani"]),
    ("AMD", &["dram"]),
    ("AOA", &["kwanza"]),
    ("ARS", &[]),
    ("AUD", &["dollar"]),
    ("AWG", &["florin"]),
    ("AZN", &["manat"]),
    ("BBD", &["dollar"]),
    ("BDT", &["taka"]),
    ("BGN", &["leva"]),
    ("BHD", &["dinar"]),
    ("BIF", &["franc"]),
    ("BMD", &["dollar"]),
    ("BND", &["dollar"]),
    ("BOV", &[]),
    ("BRL", &["reais"]),
    ("BSD", &["dollar"]),
    ("BTN", &["ngultrum"]),
    ("BWP", &[]),
    ("BYN", &["rubles", "ruble"]),
    ("BZD", &["dollar"]),
    ("CAD", &["dollar"]),
    ("CDF", &["franc"]),
    ("CHF", &["franc"]),
    ("CHW", &[]),
    ("CLF", &[]),
    ("CLP", &[]),
    ("CNY", &["yuan", "renminbi", "rmb"]),
    ("CRC", &["colones"]),
    ("CUC", &[]),
    ("CVE", &["escudo"]),
    ("CZK", &["koruna"]),
    ("DJF", &["franc"]),
    ("DKK", &["krone", "kroner"]),
    ("DOP", &[]),
    ("DZD", &["dinar"]),
    ("EGP", &["pound"]),
    ("ERN", &["nakfa"]),
    ("ETB", &["birr"]),
    ("EUR", &["euro"]),
    ("FJD", &["dollar"]),
    ("FKP", &["pound"]),
    ("GBP", &["pound", "sterling"]),
    ("GHS", &["cedi"]),
    ("GIP", &["pound"]),
    ("GMD", &["dalasi"]),
    ("GNF", &["franc"]),
    ("GTQ", &["quetzal"]),
    ("GYD", &["dollar"]),
    ("HKD", &["dollar"]),
    ("HNL", &["lempira"]),
    ("HRK", &["kuna"]),
    ("HTG", &["gourde"]),
    ("HUF", &["forint"]),
    ("IDR", &["rupiah"]),
    ("ILS", &["shekel"]),
    ("INR", &["rupee"]),
    ("IQD", &["dinar"]),
    ("IRR", &["rial"]),
    ("ISK", &["krona", "kronur"]),
    ("JMD", &["dollar"]),
    ("JOD", &["dinar"]),
    ("JPY", &["yen"]),
    ("KES", &["shilling"]),
    ("KHR", &["riel"]),
    ("KMF", &["franc"]),
    ("KPW", &["won"]),
    ("KRW", &["won"]),
    ("KWD", &["dinar"]),
    ("KYD", &["dollar"]),
    ("KZT", &["tenge"]),
    ("LAK", &["kip"]),
    ("LBP", &["pound"]),
    ("LKR", &["rupee"]),
    ("LRD", &["dollar"]),
    ("LSL", &["maloti"]),
    ("LYD", &["dinar"]),
    ("MDL", &["lei"]),
    ("MKD", &["denar"]),
    ("MMK", &["kyat"]),
    ("MNT", &["tugrik"]),
    ("MRU", &["ouguiya"]),
    ("MUR", &["rupee"]),
    ("MVR", &["rufiyaa"]),
    ("MWK", &["kwacha"]),
    ("MXN", &[]),
    ("MXV", &[]),
    ("MYR", &["ringgit"]),
    ("MZN", &["metical"]),
    ("NAD", &["dollar"]),
    ("NGN", &["naira"]),
    ("NIO", &["cordoba"]),
    ("NOK", &["krone", "kroner"]),
    ("NPR", &["rupee"]),
    ("NZD", &["dollar"]),
    ("OMR", &["rial"]),
    ("PAB", &["balboa"]),
    ("PGK", &[]),
    ("PKR", &["rupee"]),
    ("PLN", &["zloty"]),
    ("PYG", &["guarani"]),
    ("QAR", &["riyal"]),
    ("RSD", &["dinar"]),
    ("RWF", &["franc"]),
    ("SAR", &["riyal"]),
    ("SBD", &["dollar"]),
    ("SCR", &["rupee"]),
    ("SDG", &["pound"]),
    ("SEK", &["krona", "kronor"]),
    ("SGD", &["dollar"]),
    ("SHP", &["pound"]),
    ("SLE", &["leones"]),
    ("SLL", &["leones"]),
    ("SRD", &["dollar"]),
    ("SSP", &["pound"]),
    ("STN", &["dobra"]),
    ("SVC", &["colones"]),
    ("SYP", &["pound"]),
    ("SZL", &["lilangeni", "emalangeni"]),
    ("THB", &["baht"]),
    ("TJS", &["somoni"]),
    ("TMT", &["manat"]),
    ("TND", &["dinar"]),
    ("TTD", &["dollar"]),
    ("TWD", &["dollar"]),
    ("TZS", &["shilling"]),
    ("UAH", &["hryvnia"]),
    ("UGX", &["shilling"]),
    ("USD", &["dollar", "dolyar", "dolyares", "dolares", "usd"]),
    ("USN", &[]),
    ("UYI", &[]),
    ("UYU", &[]),
    ("UYW", &[]),
    ("UZS", &["soum"]),
    ("VED", &["bolivar"]),
    ("VES", &["bolivar", "bolivares"]),
    ("VND", &["dong"]),
    ("VUV", &["vatu"]),
    ("WST", &[]),
    ("XAF", &["franc"]),
    ("XAG", &[]),
    ("XAU", &[]),
    ("XBA", &[]),
    ("XBB", &[]),
    ("XBC", &[]),
    ("XBD", &[]),
    ("XCD", &["dollar"]),
    ("XCG", &["guilder"]),
    ("XDR", &[]),
    ("XOF", &["franc"]),
    ("XPD", &[]),
    ("XPF", &["franc"]),
    ("XPT", &[]),
    ("XSU", &[]),
    ("XTS", &[]),
    ("XUA", &[]),
    ("XXX", &[]),
    ("YER", &["rial"]),
    ("ZAR", &["rand"]),
    ("ZMW", &["kwacha"]),
    ("ZWG", &[]),
    ("ZWL", &["dollar"]),
];

static NAMES_OF_OTHER_MONEY: LazyLock<HashSet<&'static str>> =
    LazyLock::new(|| OTHER_MONEY.iter().flat_map(|(_, names)| *names).copied().collect());

pub(super) fn is_other_money(key: &str) -> bool {
    is_with_a_linker(key, |key| {
        NAMES_OF_OTHER_MONEY.contains(key) || NAMES_OF_OTHER_MONEY.contains(key.strip_suffix('s').unwrap_or(key))
    })
}

/// In small letters a code is one only when it touches a number, and then no number is read.
pub(super) fn is_other_money_code(typed: &str) -> bool {
    OTHER_MONEY.iter().any(|(code, _)| *code == typed)
}

/// A word that makes another amount of the number: a part of the money, more of it, or less.
pub(super) fn changes_the_number(key: &str) -> bool {
    const PARTS: [&str; 12] = [
        "centavo", "centavos", "centabo", "centabos", "sentabo", "sentabos", "sentimo", "sentimos", "cent", "cents",
        "cts", "ctvs",
    ];
    is_with_a_linker(key, |key| PARTS.contains(&key)) || makes_it_less(key) || matches!(key, "grand" | "k" | "m")
}

/// At the start of a clause it is also about the amount before it.
pub(super) fn makes_it_less(key: &str) -> bool {
    is_with_a_linker(key, |key| {
        matches!(key, "minus" | "less" | "bawas" | "tawad" | "discount" | "sukli")
    })
}

/// The Tagalog roots about paying and owing.
pub const ROOTS: [&str; 5] = ["bayad", "utang", "singil", "kuha", "kolekt"];

/// The forms of a root with a change inside it: bayad is also binayad, bumayad, nayad, mayad and, before an ending, bayar.
/// What Tagalog puts around a root changes nothing in it, as in "sisingilin" and "pinambayad".
pub fn forms_of(root: &str) -> Vec<String> {
    let mut roots = vec![root.to_string()];
    roots.extend(root.strip_suffix('d').map(|start| format!("{start}r")));
    let forms = |root: String| {
        let (first, rest) = root.split_at(1);
        if "aeiou".contains(first) {
            return vec![root];
        }
        let inside = ["in", "um"].map(|inside| format!("{first}{inside}{rest}"));
        let changed = ["n", "m", "ng"].map(|sound| format!("{sound}{rest}"));
        [vec![root.clone()], inside.to_vec(), changed.to_vec()].concat()
    };
    roots.into_iter().flat_map(forms).collect()
}

static FORMS_ABOUT_PAYING: LazyLock<Vec<String>> = LazyLock::new(|| ROOTS.into_iter().flat_map(forms_of).collect());

/// The families of "bayad", "pay", "utang", "owe", "singil" and "collect", and of money that is taken or given back.
///
/// Decided: a root is found inside a word, because its parts stand around it.
pub(super) fn is_about_paying(key: &str) -> bool {
    const INSIDE: [&str; 3] = ["paid", "collect", "koleksyon"];
    const PAY_AND_OWE: [&str; 43] = [
        "payed",
        "debt",
        "debts",
        "indebted",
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
            | "kunin"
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
    is_taken
        || PAY_AND_OWE.contains(&key)
        || INSIDE.iter().any(|part| key.contains(part))
        || FORMS_ABOUT_PAYING.iter().any(|form| key.contains(form))
}

/// A word that takes back what was said. "Ay" and the words for "no" need more than the word.
pub(super) fn is_correcting(key: &str) -> bool {
    // "Palang" is "pa lang", and not "pala" with a linker.
    key != "palang"
        && is_with_a_linker(key, |key| {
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
                    | "sorry"
                    | "actually"
                    | "teka"
                    | "rather"
                    | "palitan"
                    | "delete"
                    | "burahin"
                    | "or"
                    | "o"
            )
        })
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

/// A short form with a point that ends no sentence, as in "Mr. Cruz" and "Sto. Niño".
///
/// Decided: the list is closed, and it has only what stands before a name or a number. After each other word a point ends
/// the sentence, because "Nagbayad si Ben. Kaha 3,270" is two of them.
pub(super) fn is_short_form(key: &str) -> bool {
    matches!(
        key,
        "mr" | "mrs" | "ms" | "dr" | "gng" | "g" | "bb" | "st" | "sta" | "sto" | "no" | "blk" | "brgy" | "ma"
    )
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
