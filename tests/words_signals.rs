//! The rule "A signal never passes silently", by the tables of the families in
//! docs/plans/blueprint/steps/step-1.md. Each test builds its sentences from small lists and tries each of them with every
//! blank: it is in a form of the table, or it can not be saved.

use app::words::forms::{FORMS, Hint, Says};
use app::words::numbers::{Cut, NotMoney, Number, Reading};
use app::words::signals::{OTHER_MONEY, ROOTS, forms_of};
use app::words::slip::{Answer, Lists};
use proptest::prelude::*;
use regex::Regex;
use serde_json::{Value, json};
use std::sync::LazyLock;

#[path = "support/words.rs"]
mod words;
use words::{answer, check_whole, cut, cut_with, lists};

const LABELS: [&str; 2] = ["yelo", "sweldo ni Ben"];
const AMOUNTS: [&str; 3] = ["₱90", "90 pesos", "siyamnapu"];
const SECOND: [&str; 3] = [" sabon 250", ", sabon 250", ""];
const BLANKS: [&str; 8] = [
    "drawer_now",
    "paid_out",
    "wallet_in",
    "not_paid",
    "old_debts_paid",
    "i_took",
    "stays_for_tomorrow",
    "said_total",
];

/// One to five words that mean nothing here.
fn far(words: usize) -> String {
    ["galing", "doon", "kanina", "umaga", "tindahan"][..words].join(" ")
}

/// The signal at every place of the part of the first amount.
fn places(label: &str, signal: &str, amount: &str) -> Vec<String> {
    let mut places = vec![
        format!("{signal} {amount}"),
        format!("{signal} {label} {amount}"),
        format!("{label} {signal} {amount}"),
        format!("{label} {amount} {signal}"),
    ];
    for filler in ["po", "na", "ng", "nang", "lang"] {
        places.push(format!("{label} {signal} {filler} {amount}"));
        places.push(format!("{label} {amount} {filler} {signal}"));
    }
    for words in 1..=5 {
        places.push(format!("{label} {signal} {} {amount}", far(words)));
        places.push(format!("{label} {amount} {} {signal}", far(words)));
    }
    places
}

/// Every sentence with one signal, with and without a second amount.
fn sentences(signals: &[&str]) -> Vec<String> {
    let mut sentences = Vec::new();
    for signal in signals {
        for label in LABELS {
            for amount in AMOUNTS {
                for place in places(label, signal, amount) {
                    sentences.extend(SECOND.map(|second| format!("{place}{second}.")));
                }
            }
        }
    }
    sentences
}

/// An answer for one or two amounts, with the blank of each. Without words in the sentence nothing can be paid for.
struct Blanks {
    goes_to: Vec<&'static str>,
    has_words: bool,
    answer: Answer,
}

static ANSWERS: LazyLock<Vec<Blanks>> = LazyLock::new(|| {
    let all = || BLANKS.into_iter().chain(["taken_back"]);
    let one = all().map(|first| vec![first]);
    let second = ["paid_out", "not_paid", "old_debts_paid", "taken_back"];
    let two = all().flat_map(|first| second.map(|second| vec![first, second]));
    one.chain(two)
        .flat_map(|goes_to| [(goes_to.clone(), false), (goes_to, true)])
        .map(|(goes_to, has_words)| {
            let lines: Vec<Value> = goes_to
                .iter()
                .enumerate()
                .map(|(at, to)| line(format!("n{}", at + 1), to, has_words))
                .collect();
            Blanks {
                goes_to,
                has_words,
                answer: answer("day.close", &json!(lines)),
            }
        })
        .collect()
});

fn line(number: impl ToString, goes_to: &str, has_words: bool) -> Value {
    let what: &[&str] = if has_words { &["w1"] } else { &[] };
    let number = number.to_string();
    json!({
        "number": number, "goes_to": goes_to, "what": what,
        // Two people, so that "not paid" and "paid an old debt" go together.
        "person": if number == "n2" { "p2" } else { "p1" },
        "place": (goes_to == "wallet_in").then_some("m3"),
    })
}

/// Where the amounts go in each answer that may be saved.
fn saved(cut: &Cut) -> Vec<&'static [&'static str]> {
    let (count, has_words, lists) = (cut.numbers().count(), cut.words().count() > 0, lists());
    if count > 2 {
        // "90 mga fifties, 250": the plural is a number of its own, and it is asked.
        assert!(cut.numbers().any(|number| matches!(number.reading, Reading::Ask(_))));
        return Vec::new();
    }
    let answers = ANSWERS
        .iter()
        .filter(|blanks| blanks.goes_to.len() == count && blanks.has_words == has_words);
    answers
        .filter(|blanks| {
            let checked = check_whole(cut, &lists, &blanks.answer);
            let checked = checked.expect("an answer about this sentence");
            checked.may_be_saved()
        })
        .map(|blanks| blanks.goes_to.as_slice())
        .collect()
}

/// No sentence can be saved, with any blanks.
fn assert_all_asked(sentences: &[String]) {
    let silent: Vec<&String> = sentences
        .iter()
        .filter(|sentence| !saved(&cut(sentence)).is_empty())
        .collect();
    assert!(
        silent.is_empty(),
        "{} of {}: {silent:#?}",
        silent.len(),
        sentences.len()
    );
}

#[test]
fn the_sentences_can_be_saved_without_a_signal() {
    for sentence in sentences(&["kahapon"]) {
        assert!(!saved(&cut(&sentence)).is_empty(), "{sentence}");
    }
}

#[test]
fn an_amount_for_each_never_passes() {
    assert_all_asked(&sentences(&[
        "@",
        "x",
        "×",
        "*",
        "/",
        "each",
        "per",
        "kada",
        "bawat",
        "tig",
        "tig-",
        "tiglilima",
        "tig-isa",
        "bawat washer",
    ]));
}

#[test]
fn another_money_never_passes() {
    assert_all_asked(&sentences(&[
        "$", "€", "£", "¥", "₩", "฿", "₿", "＄", "dollar", "dollars", "dolyar", "euro", "euros", "yen", "yuan", "won",
        "baht", "rupee", "rupees", "pound", "pounds", "riyal", "dirham", "ringgit", "dong",
    ]));
}

#[test]
fn a_code_of_another_money_beside_an_amount_never_passes() {
    for code in ["USD", "EUR", "JPY", "SGD", "AED", "SAR", "HKD", "XAU"] {
        for amount in AMOUNTS {
            for (before, after) in [("", ""), ("po ", " po"), ("na ", " na")] {
                assert_all_asked(&[
                    format!("yelo {code} {before}{amount}."),
                    format!("yelo {amount}{after} {code}."),
                    format!("yelo {code} {amount} sabon 250."),
                ]);
            }
        }
        for code in [code.to_string(), code.to_lowercase()] {
            assert_all_asked(&[format!("yelo {code}90."), format!("yelo 90{code}.")]);
        }
    }
    assert!(!saved(&cut("Yelo PHP 90.")).is_empty());
}

#[test]
fn each_code_and_each_name_of_another_money_never_passes() {
    for (code, names) in OTHER_MONEY {
        assert_all_asked(&[format!("yelo {code} 90."), format!("yelo 90 {code}, sabon 250.")]);
        for name in names {
            assert_all_asked(&[
                format!("yelo 90 {name}."),
                format!("yelo 90 {name}s, sabon 250."),
                format!("{name} 90 yelo."),
            ]);
        }
    }
    // Their name is "peso" or a word of every day, or they are no money that somebody pays with.
    let without = OTHER_MONEY.iter().filter(|(_, names)| names.is_empty());
    let without: Vec<&str> = without.map(|(code, _)| *code).collect();
    let expected = "ARS BOV BWP CHW CLF CLP CUC DOP MXN MXV PGK USN UYI UYU UYW WST XAG XAU XBA XBB XBC XBD XDR XPD XPT XSU \
                    XTS XUA XXX ZWG";
    assert_eq!(without.join(" "), expected);
}

#[test]
fn each_form_of_a_root_about_paying_never_passes() {
    let forms = ROOTS.iter().flat_map(|root| forms_of(root));
    let forms: Vec<String> = forms
        .flat_map(|form| [form.clone(), format!("i{form}"), format!("na{form}an")])
        .collect();
    for made in [
        "binayad", "ibinayad", "nayad", "mayad", "bumayad", "bayar", "sumingil", "kinolekt", "kumuha", "ngolekt",
    ] {
        assert!(forms.iter().any(|form| form == made), "{made}");
    }
    let english = ["payed", "debt", "debts", "koleksyon"].map(String::from);
    for form in forms.iter().chain(&english) {
        let mut all = places("yelo", &format!("tubig {form}"), "₱90");
        all.extend([
            format!("{form} ni Tess 90."),
            format!("Tess {form} 90."),
            format!("Tess 90, {form}."),
        ]);
        let silent = |text: &&String| !saved(&cut(text)).is_empty() && !is_a_form(text);
        assert_eq!(all.iter().find(silent), None);
    }
}

/// "Bayad ni Tess 90" and "utang ni Tess 90" are rows of the forms.
fn is_a_form(text: &str) -> bool {
    ["bayad ni Tess", "utang ni Tess"]
        .iter()
        .any(|form| text.starts_with(form))
}

#[test]
fn a_scale_or_a_plural_never_passes() {
    assert_all_asked(&sentences(&[
        "k",
        "m",
        "hundreds",
        "thousands",
        "twenties",
        "fifties",
        "nineties",
        "tens",
        "millions",
    ]));
    // "Grand" is a thousand only as the last word of a part, right after a number.
    let sentences = sentences(&["grand"]);
    let (last, others): (Vec<String>, Vec<String>) = sentences.into_iter().partition(|sentence| {
        let part = sentence.trim_end_matches('.').split(',').next().unwrap_or_default();
        let before = part.strip_suffix(" grand").unwrap_or_default();
        let before = ["po", "na", "ng", "nang", "lang"]
            .iter()
            .fold(before, |text, word| text.trim_end_matches(word).trim_end());
        before.ends_with("90") || before.ends_with("siyamnapu")
    });
    assert_all_asked(&others);
    for sentence in last {
        let read = words::readings(&sentence);
        assert!(["90000", "ask"].contains(&read[0].as_str()), "{sentence} {read:?}");
    }
}

#[test]
fn a_minus_never_passes() {
    for dash in ["-", "−", "–", "—", "-\u{200B}", "+"] {
        for label in LABELS {
            for second in SECOND {
                let sentences: Vec<String> = [
                    "90",
                    "₱90",
                    "₱ 90",
                    "Php 90",
                    "Php90",
                    "P90",
                    "P 90",
                    "₱\u{A0}90",
                    "Php ₱90",
                ]
                .iter()
                .flat_map(|amount| {
                    [
                        format!("{label} {dash}{amount}{second}."),
                        format!("{label} ₱{dash}90{second}."),
                        format!("{label} ₱90{dash}{second}."),
                        format!("{label} 90 pesos{dash}{second}."),
                        format!("{label}{dash}{amount}{second}."),
                    ]
                })
                .collect();
                for sentence in sentences {
                    let read = cut(&sentence);
                    let asks = saved(&read).is_empty();
                    assert!(asks, "{sentence}");
                }
            }
        }
    }
}

#[test]
fn a_signal_never_passes_without_a_form() {
    assert_all_asked(&sentences(
        &[
            "bayad",
            "binayaran",
            "bayaran",
            "paid",
            "payment",
            "nangutang",
            "owing",
            "singil",
            "collected",
            "kolekta",
            "mali",
            "pala",
            "mean",
            "este",
            "correction",
            "hindi",
            "->",
            "=>",
            "➡️",
            "<-",
            "save",
            "i-save",
            "close",
            "isara",
        ]
        .map(|signal| format!("tubig {signal}"))
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>(),
    ));
}

fn is_about_a_count(says: Says) -> bool {
    matches!(says, Says::Count | Says::CountThenAmount)
}

fn signal_forms() -> impl Iterator<Item = &'static (&'static str, Says)> {
    let is_one = |says: Says| !is_about_a_count(says) && !matches!(says, Says::Date | Says::DateAtTheStart);
    FORMS.iter().filter(move |(_, says)| is_one(*says))
}

const PAID_IN: &[&str] = &["wallet_in", "old_debts_paid"];
const PAID_OUT: &[&str] = &["paid_out", "i_took"];
const OWED: &[&str] = &["not_paid"];

/// The plain words and the signals of the forms.
const PLAIN: &str = "Tess Ben yelo tubig may will na po si sina ng siya sila ako kami ni nina ang niya nila already me us i was \
                     by we were ko namin pa pang did has mo kahapon";
const SIGNALS: &str = "nagbayad binayaran bayad utang paid hindi magbabayad not pay owes unpaid pala mali mean i-save isave \
                       save -> took kinuha daw wala walang didn't hasn't didnt hasnt";
const NAMES: &str = "Tess Ben yelo tubig may will";
/// The signals that are a name right after "si" and "ni". The others stand around a name.
static AFTER_SI: LazyLock<Regex> = LazyLock::new(|| {
    let names = "nagbayad|binayaran|bayad|utang|paid|hindi|magbabayad|not|pay|owes|unpaid|pala|mali|mean|i-save|isave|save|\
                 didnt|hasnt";
    Regex::new(&format!(r"\b(si|sina|ni|nina) (?:{names}) ")).expect("a pattern")
});

/// Another matcher for the same table: a regular expression for the sentences that are sure, over words with a space
/// after each.
static SURE: LazyLock<Regex> = LazyLock::new(|| {
    let any = |words: &str| format!("(?:{})", words.split_whitespace().collect::<Vec<_>>().join("|"));
    let plain = any(PLAIN);
    let slot = |slot: &str| match slot {
        "N" => r"\d+ ".to_string(),
        "LABEL" => format!("{plain} (?:(?:{plain}|ay) ){{0,5}}"),
        "THING" => format!("{plain} "),
        "LISTED" => "Tess ".to_string(),
        "PERSON" => format!("(?:{} |(?:(?:Tess|Ben) ){{2,6}})", any(NAMES)),
        words => format!("(?:{}) ", words.replace('/', "|")),
    };
    let row = |form: &str| -> String {
        let slots = form.split(' ').map(|word| match word.strip_prefix('(') {
            Some(word) => format!("(?:{})?", slot(word.trim_end_matches(')'))),
            None => slot(word),
        });
        slots.collect()
    };
    let (mut anywhere, mut at_the_end) = (Vec::new(), Vec::new());
    for (form, says) in signal_forms() {
        match says {
            Says::Way(_) => anywhere.push(format!("{}(?:(?:po|na|kahapon) )*", row(form))),
            Says::TakenBack => anywhere.push(row(form)),
            Says::Nothing => at_the_end.push(row(form)),
            Says::Count | Says::CountThenAmount | Says::Date | Says::DateAtTheStart => {}
        }
    }
    // A clause without a signal. "Ay" is none between a label and its amount, and after the last amount only a small word, a
    // listed name, a month or a word that begins a place or a person can stand.
    anywhere.push(format!(
        r"(?:{plain} (?:(?:{plain}|ay) )*)?(?:\d+ (?:(?:{plain} )*\d+ )*(?:(?:po|na|ng|kahapon) )*(?:(?:Tess|by|si|sina|ni|nina|may) (?:{plain} )*)?)?"
    ));
    let (form, end) = (anywhere.join("|"), at_the_end.join("|"));
    Regex::new(&format!("^(?:{form})(?:, (?:{form}))*(?:, (?:{end}))?$")).expect("a pattern")
});

/// Each sentence that a form can be, with its slots filled.
fn sentences_of(form: &str) -> Vec<Vec<&str>> {
    let mut sentences = vec![Vec::new()];
    let mut numbers = ["150", "95"].into_iter();
    for slot in form.split(' ') {
        let word = slot.trim_matches(['(', ')']);
        let mut words: Vec<Option<&str>> = match word {
            "N" => vec![numbers.next()],
            "LABEL" | "THING" => vec![Some("yelo")],
            "LISTED" => vec![Some("Tess")],
            "PERSON" => vec![Some("Tess"), Some("Ben")],
            words => words.split('/').map(Some).collect(),
        };
        if slot.starts_with('(') {
            words.push(None);
        }
        sentences = sentences
            .iter()
            .flat_map(|sentence: &Vec<&str>| {
                words
                    .iter()
                    .map(|word| sentence.iter().copied().chain(*word).collect::<Vec<&str>>())
            })
            .collect();
    }
    sentences
}

/// Where the amounts go in each answer that leaves nothing open.
fn sure(cut: &Cut) -> Vec<&'static [&'static str]> {
    let (count, has_words, lists) = (cut.numbers().count(), cut.words().count() > 0, lists());
    let answers = ANSWERS
        .iter()
        .filter(|blanks| blanks.goes_to.len() == count && blanks.has_words == has_words);
    answers
        .filter(|blanks| {
            let checked = check_whole(cut, &lists, &blanks.answer);
            checked.expect("an answer about this sentence").open.is_empty()
        })
        .map(|blanks| blanks.goes_to.as_slice())
        .collect()
}

#[test]
fn each_row_of_the_forms_says_what_it_says() {
    for (form, says) in signal_forms() {
        for words in sentences_of(form) {
            let sentence = words.join(" ");
            let answers = match says {
                Says::Way(_) | Says::TakenBack => sure(&cut(&sentence)),
                Says::Nothing => sure(&cut(&format!("yelo 90, {sentence}"))),
                Says::Count | Says::CountThenAmount | Says::Date | Says::DateAtTheStart => {
                    unreachable!("not in the signal forms")
                }
            };
            let expected: &[&str] = match says {
                Says::Way(Hint::CameToUs) => PAID_IN,
                Says::Way(Hint::WentOut) => PAID_OUT,
                Says::Way(Hint::StillOwed) => OWED,
                Says::TakenBack => &["taken_back"],
                Says::Nothing => &BLANKS,
                Says::Count | Says::CountThenAmount | Says::Date | Says::DateAtTheStart => {
                    unreachable!("not in the signal forms")
                }
            };
            let mut first: Vec<&str> = answers.iter().map(|answer| answer[0]).collect();
            first.dedup();
            assert_eq!(first, expected, "{sentence}");
        }
    }
}

/// Whether the sentence is sure exactly when the pattern says so.
fn assert_as_the_table(words: &[&str]) {
    let is_number = |word: &&str| word.parse::<u32>().is_ok();
    let has_two_beside = words
        .windows(2)
        .any(|two| two.iter().all(is_number) || two == [",", ","]);
    let numbers = words.iter().filter(|word| is_number(word)).count();
    if has_two_beside || !(1..=2).contains(&numbers) {
        return;
    }
    let sentence = words.join(" ");
    let is_sure = !sure(&cut(&sentence)).is_empty();
    let with_names = format!("{sentence} ");
    let with_names = AFTER_SI.replace_all(&with_names, "$1 yelo ");
    // "150, 150" can be one amount of thousands.
    let can_be_thousands = words
        .windows(3)
        .any(|three| is_number(&three[0]) && three[1] == "," && three[2] == "150");
    let expected = SURE.is_match(&with_names) && !can_be_thousands;
    assert_eq!(is_sure, expected, "{sentence}");
}

#[test]
fn another_word_at_any_place_of_a_form_is_asked() {
    for (form, _) in signal_forms() {
        for words in sentences_of(form) {
            assert_as_the_table(&words);
            for at in 0..=words.len() {
                for word in ["tubig", "daw", "hindi", "ng", "Ben", "na", "95", ","] {
                    let mut words = words.clone();
                    words.insert(at, word);
                    assert_as_the_table(&words);
                }
                if at < words.len() {
                    let mut words = words.clone();
                    words.remove(at);
                    assert_as_the_table(&words);
                }
            }
        }
    }
}

/// The words of each slot in the forms of a count.
fn words_of(slot: &str) -> Vec<&str> {
    match slot {
        "COUNT" => vec!["20"],
        "COUNTED" => vec!["sasakyan", "kilo"],
        "MEASURE" => vec!["kilo"],
        "ANY" => vec!["washer", "sasakyan", "kilo"],
        "THING" => vec!["yelo", "washer"],
        "TIMES" => vec!["@", "*", "x", "tig"],
        "PER" => vec!["/", "per", "kada", "bawat"],
        "TIG-N" => vec!["tig-90"],
        "N" => vec!["90"],
        words => words.split('/').collect(),
    }
}

/// The forms of a count as a regular expression.
static COUNTS: LazyLock<Regex> = LazyLock::new(|| {
    let rows = FORMS
        .iter()
        .filter(|(_, says)| is_about_a_count(*says))
        .map(|(form, _)| {
            let slots = form.split(' ').map(|slot| {
                let word = slot.trim_matches(['(', ')']);
                let words = match word {
                    // Any word that is no signal.
                    "THING" => "yelo|washer|tubig|lang|na|sa".to_string(),
                    "N" => r"\d+".to_string(),
                    word => words_of(word)
                        .iter()
                        .map(|word| regex::escape(word))
                        .collect::<Vec<_>>()
                        .join("|"),
                };
                format!("(?:(?:{words}) ){}", if slot.starts_with('(') { "?" } else { "" })
            });
            slots.collect::<String>()
        });
    let rows = rows.collect::<Vec<_>>().join("|");
    Regex::new(&format!("^(?:{rows})(?:(?:na|po|lang|kahapon) )*$")).expect("a pattern")
});

fn count_sentences() -> Vec<Vec<&'static str>> {
    let mut all = Vec::new();
    for (form, _) in FORMS.iter().filter(|(_, says)| is_about_a_count(*says)) {
        let mut sentences: Vec<Vec<&str>> = vec![Vec::new()];
        for slot in form.split(' ') {
            let mut words: Vec<Option<&str>> = words_of(slot.trim_matches(['(', ')'])).into_iter().map(Some).collect();
            if slot.starts_with('(') {
                words.push(None);
            }
            sentences = sentences
                .iter()
                .flat_map(|sentence| {
                    words
                        .iter()
                        .map(|word| sentence.iter().copied().chain(*word).collect::<Vec<&str>>())
                })
                .collect();
        }
        all.extend(sentences);
    }
    all
}

fn is_count(text: &str) -> bool {
    words::readings(text).iter().any(|reading| reading == "count")
}

#[test]
fn a_count_is_sure_only_in_a_whole_form() {
    for words in count_sentences() {
        assert!(is_count(&words.join(" ")), "{words:?}");
        for at in 0..=words.len() {
            for word in [
                "tubig", "lang", "na", "(", ")", "/", "\"", ":", "&", "#", "+", "[", "@", "sa", "GCash", "500", "20",
                "₱", "pesos", "$", "each",
            ] {
                let mut words = words.clone();
                words.insert(at, word);
                // A money mark at the amount changes nothing, and at the count it makes an amount.
                let is_at_the_count = |at: Option<usize>| at.is_some_and(|at| words.get(at) == Some(&"20"));
                let is_mark = ["₱", "pesos"].contains(&word);
                let has_a_mark = is_mark && (is_at_the_count(Some(at + 1)) || is_at_the_count(at.checked_sub(1)));
                let without: Vec<&str> = words
                    .iter()
                    .copied()
                    .filter(|word| !["₱", "pesos"].contains(word))
                    .collect();
                let is_form = !has_a_mark && COUNTS.is_match(&format!("{} ", without.join(" ")));
                let sentence = words.join(" ");
                assert!(is_form || !is_count(&sentence), "{sentence}");
                assert!(is_mark || !is_form || is_count(&sentence), "{sentence}");
            }
        }
    }
}

#[test]
fn a_count_is_sure_only_when_the_text_is_no_list_of_amounts() {
    let counts = [
        "20 sasakyan",
        "3 na washer",
        "yelo 3 kilo 1,250",
        "3 kilo @ 1,250",
        "90 motor lang",
    ];
    let others = [
        "kaha 4,200",
        "sarado na",
        "1,250",
        "tatlong washer",
        "alas 8",
        "400 each",
    ];
    let amounts_first = [
        "500 yelo",
        "₱500 helper",
        "500 pesos helper",
        "500₱ tray",
        "₱500",
        "- 500 yelo",
        "3.2 yelo",
        "500 sa yelo",
    ];
    for end in [", ", ". ", "\n", "; "] {
        for count in counts {
            for other in others {
                for text in [[count, other], [other, count]] {
                    assert!(is_count(&text.join(end)), "{text:?}");
                }
                for more in counts.iter().chain(&amounts_first).chain(&["500 helper", "90 piraso"]) {
                    for text in [
                        [count, other, more],
                        [more, other, count],
                        [other, more, count],
                        [more, count, other],
                    ] {
                        let asked = words::readings(&text.join(end).replace("tatlong washer", "sweldo"));
                        assert!(!asked.contains(&"count".to_string()), "{text:?}");
                    }
                }
            }
        }
    }
}

#[test]
fn a_date_in_the_middle_of_a_list_is_asked() {
    let short = [
        "August 20",
        "Feb. 20",
        "20 Enero",
        "20 ng Enero",
        "ika-20 ng Enero",
        "20th August",
        "1/20",
    ];
    let clauses = [("Ben 40", "40"), ("yelo 90", "90"), ("sabon 250", "250")];
    for date in short {
        let sure = [format!("noong {date}"), format!("{date}, 2027"), "1/20/2027".into()];
        let sure = if date == "1/20" { &sure[..1] } else { &sure[..] };
        for (text, is_always_sure) in sure.iter().map(|text| (text.as_str(), true)).chain([(date, false)]) {
            for end in [", ", "; ", ". ", "\n"] {
                for at in 0..=clauses.len() {
                    let mut texts = clauses.map(|(text, _)| text).to_vec();
                    let mut expected = clauses.map(|(_, amount)| amount).to_vec();
                    texts.insert(at, text);
                    let is_sure = is_always_sure || at == 0 || end == "\n";
                    let numbers = if text.ends_with(", 2027") { 2 } else { 1 };
                    for _ in 0..numbers {
                        expected.insert(at, if is_sure { "date" } else { "ask" });
                    }
                    let text = texts.join(end);
                    assert_eq!(words::readings(&text), expected, "{text:?}");
                }
            }
        }
    }
}

#[test]
fn a_signal_in_a_clause_without_a_number_asks_the_whole_sentence() {
    for signal in [
        "hindi pa nagbayad",
        "unpaid",
        "Tess paid me",
        "i-save mo ito",
        "bawat washer",
        "in dollars",
        "USD",
        "each",
        "utang",
        "mali yung tubig",
        "k",
        "/",
        "@",
        "x",
        "€",
        "centavos",
        "close the day",
        "scratch that",
        "no",
        "wala pa",
        "none",
        "never",
        "isn't",
        "isn’t",
        "didnt",
        "dont",
        "wasnt",
    ] {
        for sentence in [
            "{}, Tess 150.",
            "{}; Tess 150.",
            "{}, kahapon, Tess 150.",
            "{}, kahapon, sa bahay, Tess 150.",
            "Tess 150, {}.",
            "Tess 150, kahapon, {}.",
            "Tess 150, kahapon, sa bahay, {}.",
            "Tess 150, {}, yelo 90.",
            // A sentence of its own is about the amounts beside it.
            "{}. Tess 150.",
            "Tess 150. {}.",
            "Tess 150! {}?",
            "Tess 150\n{}",
            "{}. Kahapon. Tess 150.",
            "Tess 150. Kahapon. {}.",
        ] {
            let sentence = sentence.replace("{}", signal);
            assert!(saved(&cut(&sentence)).is_empty(), "{sentence}");
        }
    }
    let lists = lists();
    let read = cut("Yelo 90. Sabon 95. Ay mali, sorry po. Tubig 20. Helper 500.");
    let lines: Vec<Value> = (1..=4)
        .map(|number| json!({ "number": format!("n{number}"), "goes_to": "paid_out", "what": ["w1"] }))
        .collect();
    let checked = check_whole(&read, &lists, &answer("day.close", &json!(lines))).expect("a check");
    let open: Vec<String> = checked.open.iter().map(|open| open.number.to_string()).collect();
    assert_eq!(open, ["n2", "n3"]);
}

/// The numbers that are asked whatever the answer is, by their text.
fn always_asked(text: &str, lists: &Lists) -> Vec<String> {
    let cut = cut_with(text, lists);
    let asked = |number: &Number| {
        BLANKS.iter().chain(&["taken_back", "not_money"]).all(|goes_to| {
            let answer = answer(
                "day.close",
                &json!([line(number.name, goes_to, cut.words().count() > 0)]),
            );
            let checked = check_whole(&cut, lists, &answer).expect("an answer about this text");
            checked.open.iter().any(|open| open.number == number.name)
        })
    };
    let numbers = cut.numbers().filter(|number| asked(number));
    numbers.map(|number| number.shown().to_string()).collect()
}

fn with_names(people: &[&str], places: &[&str]) -> Lists {
    let add = |names: &[&str], list: Vec<String>| names.iter().map(ToString::to_string).chain(list).collect();
    let Lists {
        accounts,
        people: known,
        places: common,
    } = lists();
    Lists {
        accounts,
        people: add(people, known),
        places: add(places, common),
    }
}

/// A point says the same as "!" after each word that is not in the closed list of short forms.
#[test]
fn a_point_ends_the_sentence_after_every_other_word() {
    let lists = with_names(&["Jan Reyes", "Won Santos", "August Cruz"], &[]);
    let words = [
        "Ben", "Ben Jr", "Ben Sr", "Ben & Co", "Ben Inc", "Tess", "Dodong", "Jan", "Won", "August", "May", "Nanay",
        "Ate", "Mang", "Gcash", "BDO", "J", "Ana", "po", "Dec", "usd", "pala", "bayad", "kilo", "three",
    ];
    for before in [
        "Nagbayad si",
        "Utang ni",
        "Binigay kay",
        "Yelo 90 kay",
        "Hindi nagbayad si",
        "Padala kay",
    ] {
        for word in words {
            for after in [
                "Kaha 3,270",
                "500 sa kaha",
                "Dodong 150",
                "Mali",
                "USD 500",
                "Save 9,999",
                "Paid 150",
                "May 1,500 sa kaha",
            ] {
                let (point, mark) = (
                    format!("{before} {word}. {after}."),
                    format!("{before} {word}! {after}."),
                );
                assert_eq!(always_asked(&point, &lists), always_asked(&mark, &lists), "{point}");
                let read = |text: &str| -> Vec<Reading> {
                    cut_with(text, &lists)
                        .numbers()
                        .map(|number| number.reading.clone())
                        .collect()
                };
                assert_eq!(read(&point), read(&mark), "{point}");
            }
        }
    }
    for text in [
        "Yelo 90 kay Nanay. Mali.",
        "Padala kay Nanay. USD 500.",
        "Binigay kay Nanay. Save 9,999.",
    ] {
        assert_eq!(always_asked(text, &lists).len(), 1, "{text}");
    }
}

#[test]
fn a_point_after_a_short_form_ends_nothing() {
    let short = [
        "Mr", "Mrs", "Ms", "Dr", "Gng", "G", "Bb", "St", "Sta", "Sto", "Blk", "Brgy", "Ma",
    ];
    for short in short
        .iter()
        .flat_map(|short| [short.to_string(), short.to_lowercase(), short.to_uppercase()])
    {
        for (name, before) in [("Cruz", ""), ("Dong", ""), ("Cruz", "Yelo 90. ")] {
            let text = |point: &str| always_asked(&format!("{before}Utang ni {short}{point} {name} 150."), &lists());
            assert_eq!(text("."), text(""), "{short} {name}");
            let starts_with_a_capital = short.starts_with(char::is_uppercase);
            assert!(
                name == "Dong" || text(".").is_empty() == starts_with_a_capital,
                "{short} {name}"
            );
        }
    }
}

#[test]
fn a_sentence_that_begins_with_a_signal_asks_about_the_amount_before_it() {
    let signals = [
        "I mean",
        "Mali",
        "Ay mali",
        "Nagkamali,",
        "Este",
        "Correction",
        "Oops,",
        "Hindi",
        "No,",
        "Wala",
        "Not",
        "Scratch that,",
    ];
    for before in ["Yelo 90", "Sabon 250. Yelo 90"] {
        for end in [". ", "! ", "\n", "? "] {
            for signal in signals {
                let text = format!("{before}{end}{signal} 100.");
                assert_eq!(always_asked(&text, &lists()), ["90", "100"], "{text:?}");
                let text = format!("{before}{end}{signal}, tubig 100.");
                assert_eq!(always_asked(&text, &lists()), ["90", "100"], "{text:?}");
            }
            let text = format!("{before}{end}100 pala.");
            assert_eq!(always_asked(&text, &lists()), ["90", "100"], "{text:?}");
            let text = format!("{before}{end}Tubig 100.");
            assert_eq!(always_asked(&text, &lists()), [""; 0], "{text:?}");
        }
    }
}

#[test]
fn a_correction_asks_about_the_amount_before_it() {
    for (text, expected) in [
        ("Yelo 90, sabon 250 pala.", &["90", "250"][..]),
        ("Yelo 90. Sabon 250, tubig 100 pala.", &["250", "100"]),
        ("Yelo 90. Sabon 250 o tubig 100.", &["90", "250", "100"]),
        ("Yelo 90, bawas 10.", &["90", "10"]),
        ("Yelo 90. Bawas 10.", &["90", "10"]),
        ("Yelo 90, tawad 10.", &["90", "10"]),
        ("Yelo 90, discount 10.", &["90", "10"]),
        ("Yelo 90, sukli 10.", &["90", "10"]),
        ("Sabon 250, yelo 90, less 10.", &["90", "10"]),
        ("Yelo 90, change 10.", &[]),
        ("Change 90 to 80.", &["90", "80"]),
        ("Sabon 250, change yelo 90 to 80.", &["250", "90", "80"]),
        // A form says by itself what it takes back.
        ("Sabon 250, yelo 90, 95 pala.", &[]),
    ] {
        assert_eq!(always_asked(text, &lists()), expected, "{text}");
    }
}

#[test]
fn a_count_that_can_be_the_price_asks_both_numbers() {
    for thing in ["Yelo ", "Baboy ", ""] {
        for measure in ["kilo", "pcs", "sako", "na sako"] {
            for amount in ["3", "300", "₱300"] {
                for count in ["90.50", "1.5", "50.00", "₱50", "50 pesos"] {
                    let text = format!("{thing}{count} {measure} {amount}");
                    let asked = always_asked(&text, &lists());
                    assert_eq!(asked.len(), 2, "{text} {asked:?}");
                }
            }
        }
        for container in [
            "box", "bags", "pack", "gallon", "galon", "sako", "tray", "bote", "lata", "case", "bundle",
        ] {
            let text = format!("{thing}3 {container} 300");
            assert_eq!(always_asked(&text, &lists()), ["3", "300"], "{text}");
        }
        for measure in ["kilo", "pcs"] {
            let text = format!("{thing}90 {measure} 3");
            assert_eq!(always_asked(&text, &lists()), ["90", "3"], "{text}");
            let text = format!("{thing}3 {measure} 300");
            assert_eq!(always_asked(&text, &lists()), [""; 0], "{text}");
        }
    }
}

#[test]
fn a_listed_name_is_no_thing_and_no_signal() {
    let lists = with_names(&["Ben", "Dong Reyes"], &["Seabank", "Won Bank", "Washer Shop"]);
    for name in ["Seabank", "Ben", "Tess", "GCash", "Box at Home"] {
        for form in ["50 kilo 300", "20 sasakyan @ 90", "3 pcs 90 each"] {
            let text = format!("{name} {form}");
            let first = cut_with(&text, &lists)
                .numbers()
                .next()
                .expect("a number")
                .shown()
                .to_string();
            assert!(always_asked(&text, &lists).contains(&first), "{text}");
        }
    }
    assert_eq!(
        cut_with("Yelo 50 kilo 300", &lists)
            .numbers()
            .filter(|number| number.reading == Reading::NotMoney(NotMoney::Count))
            .count(),
        1
    );
    for text in [
        "Won Bank 150.",
        "Dong Reyes 150.",
        "Sweldo ni Dong 150.",
        "Padala sa Won Bank 150.",
        "Tess paid 150 sa Seabank.",
        "Sweldo ni Ma. Theresa 150.",
    ] {
        assert_eq!(always_asked(text, &lists), [""; 0], "{text}");
    }
    // A word of a name that says something by itself is a name only in the whole name.
    let lists = with_names(
        &["Jun Mali"],
        &["Bayad Center", "Dollar Account", "Won Bank", "Change Center"],
    );
    for (text, expected) in [
        ("Tess 150 bayad na.", &["150"][..]),
        ("Yelo 90 mali 95.", &["90", "95"]),
        ("Kuya sent 20 dollar.", &["20"]),
        ("Won 150.", &["150"]),
        ("Yelo 90 change to 95.", &["90", "95"]),
        ("Bayad Center 150.", &[]),
        ("Dollar Account 150.", &[]),
        ("Sweldo ni Mali 150.", &[]),
    ] {
        assert_eq!(always_asked(text, &lists), expected, "{text}");
    }
    // Two listed names have the word, so alone it is none of them.
    let lists = with_names(&["Won Santos", "Won Cruz"], &[]);
    assert_eq!(always_asked("Won 150.", &lists), ["150"]);
    assert_eq!(always_asked("Won Cruz 150.", &lists), [""; 0]);
}

#[test]
fn a_signal_keeps_its_meaning_beside_a_listed_name_with_it() {
    let others = "dollar dong won yen USD each per bawat tig centavo sukli minus or o change sorry not if save close kilo \
                  washer box araw percent pm";
    for signal in SIGNALS.split_whitespace().chain(others.split_whitespace()) {
        let name = format!("{signal} Center");
        for listed in [with_names(&[&name], &[]), with_names(&[], &[&name])] {
            for text in [
                format!("Yelo 90 {signal}."),
                format!("Yelo 90 {signal} 95."),
                format!("{signal} 90."),
                format!("Tess 90 {signal} na."),
                format!("Yelo 90, {signal} sabon 95."),
                format!("Yelo 90. {signal}."),
            ] {
                let read = |lists: &Lists| -> Vec<Reading> {
                    let cut = cut_with(&text, lists);
                    cut.numbers().map(|number| number.reading.clone()).collect()
                };
                assert_eq!(read(&listed), read(&lists()), "{text}");
                assert_eq!(always_asked(&text, &listed), always_asked(&text, &lists()), "{text}");
            }
        }
    }
}

proptest! {
    #[test]
    fn any_words_are_sure_exactly_by_the_table(
        words in proptest::collection::vec(
            prop_oneof![
                3 => prop::sample::select(PLAIN.split_whitespace().collect::<Vec<_>>()),
                3 => prop::sample::select(SIGNALS.split_whitespace().collect::<Vec<_>>()),
                2 => prop::sample::select(vec!["Tess", "yelo", "si", "ni"]),
                3 => prop::sample::select(vec!["150", "95"]),
                2 => Just(","),
            ],
            1..10,
        ),
    ) {
        assert_as_the_table(&words);
    }

    /// A row of the table with one word changed, and another row after it.
    #[test]
    fn a_form_beside_a_form_is_sure_exactly_by_the_table(
        first in any::<prop::sample::Index>(),
        second in any::<prop::sample::Index>(),
        at in any::<prop::sample::Index>(),
        word in prop::sample::select(PLAIN.split_whitespace().chain(SIGNALS.split_whitespace()).collect::<Vec<_>>()),
    ) {
        static SENTENCES: LazyLock<Vec<Vec<&str>>> =
            LazyLock::new(|| signal_forms().flat_map(|(form, _)| sentences_of(form)).collect());
        let mut words = [first.get(&SENTENCES).as_slice(), &[","], second.get(&SENTENCES)].concat();
        assert_as_the_table(&words);
        let at = at.index(words.len());
        words[at] = word;
        assert_as_the_table(&words);
    }
}
