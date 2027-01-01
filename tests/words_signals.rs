//! The rule "A signal never passes silently", by the tables of the families in
//! docs/plans/blueprint/steps/step-1.md. Each test builds its sentences from small lists and tries each of them with every
//! blank: it is in a form of the table, or it can not be saved.

use app::words::forms::{FORMS, Hint, Says};
use app::words::numbers::{Cut, Reading};
use app::words::slip::Answer;
use proptest::prelude::*;
use regex::Regex;
use serde_json::{Value, json};
use std::sync::LazyLock;

#[path = "support/words.rs"]
mod words;
use words::{answer, check_whole, cut, lists};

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

const PAID_IN: &[&str] = &["wallet_in", "old_debts_paid"];
const PAID_OUT: &[&str] = &["paid_out", "i_took"];
const OWED: &[&str] = &["not_paid"];

/// The plain words and the signals of the forms.
const PLAIN: &str = "Tess Ben yelo tubig may will na po si sina ng siya sila ako kami ni nina ang niya nila already me us i was \
                     by we were ko namin pa wala walang pang did didn't has hasn't mo kahapon";
const SIGNALS: &str = "nagbayad binayaran bayad utang paid hindi magbabayad not pay owes unpaid pala mali mean i-save isave \
                       save -> took kinuha daw";
const NAMES: &str = "Tess Ben yelo tubig may will";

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
    for (form, says) in FORMS {
        match says {
            Says::Way(_) => anywhere.push(format!("{}(?:(?:po|na|kahapon) )*", row(form))),
            Says::TakenBack => anywhere.push(row(form)),
            Says::Nothing => at_the_end.push(row(form)),
        }
    }
    // A clause without a signal. "Ay" is none between a label and its amount.
    anywhere.push(format!(
        r"(?:{plain} (?:(?:{plain}|ay) )*)?(?:\d+ (?:(?:{plain}|\d+) )*)?"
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
    for (form, says) in FORMS {
        for words in sentences_of(form) {
            let sentence = words.join(" ");
            let answers = match says {
                Says::Way(_) | Says::TakenBack => sure(&cut(&sentence)),
                Says::Nothing => sure(&cut(&format!("yelo 90, {sentence}"))),
            };
            let expected: &[&str] = match says {
                Says::Way(Hint::CameToUs) => PAID_IN,
                Says::Way(Hint::WentOut) => PAID_OUT,
                Says::Way(Hint::StillOwed) => OWED,
                Says::TakenBack => &["taken_back"],
                Says::Nothing => &BLANKS,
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
    assert_eq!(is_sure, SURE.is_match(&format!("{sentence} ")), "{sentence}");
}

#[test]
fn another_word_at_any_place_of_a_form_is_asked() {
    for (form, _) in FORMS {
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
            LazyLock::new(|| FORMS.iter().flat_map(|(form, _)| sentences_of(form)).collect());
        let mut words = [first.get(&SENTENCES).as_slice(), &[","], second.get(&SENTENCES)].concat();
        assert_as_the_table(&words);
        let at = at.index(words.len());
        words[at] = word;
        assert_as_the_table(&words);
    }
}
