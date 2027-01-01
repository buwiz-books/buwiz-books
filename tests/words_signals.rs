//! The rule "A signal never passes silently", by the tables of the families in
//! docs/plans/blueprint/steps/step-1.md. Each test builds its sentences from small lists and tries each of them with every
//! blank: it is in a form of the table, or it can not be saved.

use app::words::numbers::{Cut, Reading, cut};
use app::words::slip::Answer;
use serde_json::{Value, json};
use std::sync::LazyLock;

#[path = "support/words.rs"]
mod words;
use words::{answer, check_whole, lists};

const LABELS: [&str; 3] = ["yelo", "Kaha", "sweldo ni Ben"];
const AMOUNTS: [&str; 5] = ["90", "₱90", "Php 90", "90 pesos", "siyamnapu"];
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
                .map(|(at, to)| line(at + 1, to, has_words))
                .collect();
            Blanks {
                goes_to,
                has_words,
                answer: answer("day.close", &json!(lines)),
            }
        })
        .collect()
});

fn line(number: usize, goes_to: &str, has_words: bool) -> Value {
    let what: &[&str] = if has_words { &["w1"] } else { &[] };
    json!({
        "number": format!("n{number}"), "goes_to": goes_to, "what": what,
        // Two people, so that "not paid" and "paid an old debt" go together.
        "person": format!("p{number}"),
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
            checked.expect("an answer about this sentence").may_be_saved()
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
        "tigtig",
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
    for code in ["USD", "EUR", "JPY", "SGD", "AED", "SAR", "HKD", "ALL", "XAU"] {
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

/// The forms of the table "Pay and owe" with the blanks that fit.
const PAY_FORMS: &[(&str, &[&str])] = &[
    ("nagbayad si Tess", PAID_IN),
    ("nagbayad ang pinsan ko", PAID_IN),
    ("binayaran ako ni Tess", PAID_IN),
    ("binayaran ni Tess ang utang", PAID_IN),
    ("bayad ni Tess", PAID_IN),
    ("Tess paid me", PAID_IN),
    ("Tess paid", PAID_IN),
    ("binayaran ko si Tess", PAID_OUT),
    ("nagbayad ako", PAID_OUT),
    ("I paid Tess", PAID_OUT),
    ("Tess was paid", PAID_OUT),
    ("hindi pa nagbayad si Tess", OWED),
    ("wala pang bayad", OWED),
    ("Tess did not pay", OWED),
    ("unpaid", OWED),
    ("utang ni Tess", OWED),
    ("Tess owes", OWED),
    ("utang ko kay Tess", &[]),
    ("I owe Tess", &[]),
];
const PAID_IN: &[&str] = &["old_debts_paid", "wallet_in"];
const PAID_OUT: &[&str] = &["paid_out", "i_took"];
const OWED: &[&str] = &["not_paid"];

#[test]
fn a_word_about_paying_never_passes_outside_a_form() {
    assert_all_asked(&sentences(&[
        "bayad",
        "nagbayad",
        "binayaran",
        "bayaran",
        "magbayad",
        "paid",
        "pay",
        "payment",
        "utang",
        "nangutang",
        "owe",
        "owing",
        "singil",
        "siningil",
        "naningil",
        "collect",
        "collected",
        "kolekta",
    ]));
}

#[test]
fn a_form_about_paying_goes_only_to_its_blanks() {
    for (form, fits) in PAY_FORMS {
        for amount in AMOUNTS {
            for place in places("", form, amount) {
                for second in SECOND {
                    let sentence = format!("{}{second}.", place.trim());
                    for answer in saved(&cut(&sentence)) {
                        // Between two amounts without a comma the form can be about the second one.
                        let is_about_the_second =
                            second == " sabon 250" && answer.iter().skip(1).any(|to| fits.contains(to));
                        assert!(
                            fits.contains(&answer[0]) || is_about_the_second,
                            "{sentence} {answer:?}"
                        );
                    }
                }
            }
            for goes_to in *fits {
                let sentence = format!("{form} ng {amount}.");
                let answers = saved(&cut(&sentence));
                assert!(
                    answers.iter().any(|answer| **answer == [*goes_to]),
                    "{sentence} {goes_to}"
                );
            }
        }
    }
}

#[test]
fn a_correction_never_passes_outside_a_form() {
    let signals = [
        "mali",
        "pala",
        "mean",
        "este",
        "correction",
        "hindi",
        "no,",
        "ay",
        "ay mali",
        "mali pala",
        "I mean",
        "->",
        "=>",
        "→",
        "➡️",
        "<-",
        ">",
    ];
    // Between two amounts: these take the first one back.
    let forms = [
        ", ay ",
        ", ay, ",
        ", mali ",
        ", mali, ",
        " mali ",
        " mali, ",
        ", ay mali ",
        ", ay mali, ",
        " ay mali ",
        " ay mali, ",
    ]
    .into_iter()
    .chain([
        ", mali pala ",
        ", mali pala, ",
        " mali pala ",
        " mali pala, ",
        ", I mean ",
        ", I mean, ",
        " I mean ",
        " I mean, ",
    ])
    .chain([", mean ", ", mean, ", " mean ", " mean, "])
    .chain([" -> ", " => ", " → ", " ➡️ "])
    .collect::<Vec<_>>();
    for signal in signals {
        for first in AMOUNTS {
            for second in ["95", "₱95", "95 pesos"] {
                let mut middles: Vec<String> = Vec::new();
                for start in [" ", ", "] {
                    for end in [" ", ", "] {
                        middles.push(format!("{start}{signal}{end}"));
                        middles.push(format!("{start}{signal} tubig{end}"));
                        middles.extend((1..=5).map(|words| format!("{start}{signal} {}{end}", far(words))));
                        middles.extend((1..=5).map(|words| format!("{start}{} {signal}{end}", far(words))));
                    }
                }
                let between = middles.into_iter().map(|middle| {
                    let is_form = forms.contains(&middle.as_str());
                    (format!("yelo {first}{middle}{second}."), is_form)
                });
                let around = [
                    (format!("yelo {signal} {first}, {second}."), false),
                    // A comma ends the part of "no,".
                    (
                        format!("{} yelo {first}, {second}.", signal.trim_end_matches(',')),
                        false,
                    ),
                    (format!("yelo {first}, {second} {signal}."), signal == "pala"),
                    (format!("yelo {first}, tubig {second} {signal}."), false),
                    (format!("yelo {first}, {second} {} {signal}.", far(3)), false),
                ];
                for (sentence, is_form) in between.chain(around) {
                    let read = cut(&sentence);
                    if read.numbers().count() != 2 {
                        continue;
                    }
                    for answer in saved(&read) {
                        let is_grammar = signal == "ay" && !sentence.contains(", ay") && answer[0] != "taken_back";
                        // "90, 95 mali" takes the second one back.
                        let is_the_last = sentence.ends_with(" mali.") || sentence.ends_with(" mali pala.");
                        let is_the_last = is_the_last && answer[1] == "taken_back";
                        assert!(
                            (is_form && answer[0] == "taken_back") || is_grammar || is_the_last,
                            "{sentence} {answer:?}"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn an_order_never_passes_outside_a_form() {
    for signal in ["save", "i-save", "isave", "close", "isara", "i-save mo"] {
        for label in LABELS {
            for amount in AMOUNTS {
                for place in places(label, signal, amount) {
                    for second in SECOND {
                        let sentence = format!("{place}{second}.");
                        // An order that ends the part is about the whole day.
                        let is_form = place.ends_with(signal) && second != " sabon 250";
                        assert!(is_form || saved(&cut(&sentence)).is_empty(), "{sentence}");
                    }
                }
            }
        }
    }
}
