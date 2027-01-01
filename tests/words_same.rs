//! The same text typed in another way says the same, or it is asked. Each property is tried with the sentences of
//! exam/evening/sentences.json, with one sentence of each form, and with texts of any words. The fixed rows of
//! words_numbers.rs and words_check.rs try every typing too.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use app::words::forms::FORMS;
use app::words::slip::{Answer, Lists};
use proptest::prelude::*;
use serde::Deserialize;
use serde_json::{Value, json};

#[path = "support/words.rs"]
mod words;
use words::{
    IN_CAPITALS, IN_FULL_WIDTH, WITH_A_FULL_STOP, WITH_A_SPACE_AFTER_IT, WITH_OTHER_SPACES, WITH_UNSEEN_SIGNS, answer,
    assert_pesos_hide_nothing, assert_the_same, assert_the_same_or_asked, cut, lists,
};

#[derive(Deserialize)]
struct Exam {
    accounts: Vec<String>,
    places: Vec<String>,
    people: BTreeMap<String, Vec<String>>,
    sentences: Vec<Sentence>,
}

#[derive(Deserialize)]
struct Sentence {
    shop: String,
    sentence: String,
    answer: Answer,
}

const BLANKS: [&str; 9] = [
    "drawer_now",
    "paid_out",
    "wallet_in",
    "not_paid",
    "old_debts_paid",
    "i_took",
    "stays_for_tomorrow",
    "said_total",
    "taken_back",
];

/// An answer that gives a blank to each number, from this blank on.
fn answer_from(text: &str, first: usize) -> Answer {
    let cut = cut(text);
    let what: &[&str] = if cut.words().count() > 0 { &["w1"] } else { &[] };
    let lines: Vec<Value> = cut
        .numbers()
        .zip(BLANKS.iter().cycle().skip(first))
        .map(|(number, goes_to)| {
            json!({
                "number": number.name.to_string(), "goes_to": goes_to, "what": what, "person": "p1",
                "place": (*goes_to == "wallet_in").then_some("m3"),
            })
        })
        .collect();
    answer("day.close", &json!(lines))
}

/// A sentence of a form, with the first or the last word of each slot.
fn of_a_form(form: &str, is_last: bool) -> String {
    let mut numbers = ["150", "95"].into_iter();
    let mut text = String::new();
    for slot in form.split(' ').map(|slot| slot.trim_matches(['(', ')'])) {
        let word = match slot {
            "N" => numbers.next().expect("a number"),
            "₱N" => "₱150",
            "LABEL" | "THING" => "Yelo",
            "LISTED" => "Tess",
            "PERSON" => "Ben",
            "COUNT" => "20",
            "COUNTED" | "ANY" => "sasakyan",
            "MEASURE" => "kilo",
            "TIMES" => "@",
            "PER" if is_last => "per",
            "PER" => "/",
            "TIG-N" => "tig-90",
            "LEAD" => "noong",
            "MONTH" if is_last => "Feb.",
            "MONTH" => "Agosto",
            "ANY-MONTH" => "Jan.",
            "DAY" => "20",
            "YEAR" => "2027",
            "DATE" => "1/20/2027",
            "SHORT-DATE" => "1/20",
            words if is_last => words.split('/').next_back().unwrap_or(words),
            words => words.split('/').next().unwrap_or(words),
        };
        if !text.is_empty() && word != "," {
            text.push(' ');
        }
        text.push_str(word);
    }
    text
}

static TEXTS: LazyLock<Vec<(String, Lists, Answer)>> = LazyLock::new(|| {
    let exam: Exam = serde_json::from_str(include_str!("../exam/evening/sentences.json")).expect("the sentences");
    let of_the_exam = exam.sentences.iter().map(|sentence| {
        let lists = Lists {
            accounts: exam.accounts.clone(),
            people: exam.people[&sentence.shop].clone(),
            places: exam.places.clone(),
        };
        (sentence.sentence.clone(), lists, sentence.answer.clone())
    });
    let forms = FORMS
        .iter()
        .flat_map(|(form, _)| [of_a_form(form, false), of_a_form(form, true)]);
    let of_the_forms = forms.flat_map(|text| (0..BLANKS.len()).map(move |first| (text.clone(), first)));
    let of_the_forms = of_the_forms.map(|(text, first)| {
        let answer = answer_from(&text, first);
        (text, lists(), answer)
    });
    of_the_exam.chain(of_the_forms).collect()
});

const WORDS: &str = "nagbayad binayaran bayad utang paid hindi magbabayad not pay owes unpaid pala mali mean i-save -> took daw \
                     wala didn't si ni kay sa ng na po ang i we by was mo will no yelo sweldo tubig Ben Tess Dodong Nanay Mr. \
                     Gng. No. Sto. Jan. Feb. Jul. Ago. disi otso labing teen limangraan twenny mesa dinar payed kuha Jr. Mar Mayo August noong ika won USD usd sgd TOP dong k grand each per tig x @ / × # \
                     table alas am pm p.m. % washer kilo sasakyan pcs araw kaha GCash bank box at home drawer limang daan \
                     siyamnapu tatlong isang libo one fifty pesos piso ₱ Php Php. P - – + ( ) & $ : ay or";
const NUMBERS: &str = "90 150 3,270 3 20 2027 1/20 1/20/2027 90.50 ₱95 P500 500.00 1k5 9:30 50% 3x 20th tig-50 3270 1.500 9p.m. \
                       5-10 0 007 P.90 90,";

fn any_text() -> impl Strategy<Value = (String, usize)> {
    let word = prop_oneof![
        3 => prop::sample::select(WORDS.split_whitespace().collect::<Vec<_>>()),
        2 => prop::sample::select(NUMBERS.split_whitespace().collect::<Vec<_>>()),
    ];
    let end = prop_oneof![
        12 => Just(" "),
        1 => Just(""),
        2 => Just(", "),
        2 => Just(". "),
        1 => Just("\n"),
    ];
    (proptest::collection::vec((word, end), 1..9), 0..BLANKS.len()).prop_map(|(words, first)| {
        let text: String = words.into_iter().flat_map(|(word, end)| [word, end]).collect();
        (text.trim_end().to_string(), first)
    })
}

/// Each typing as one property: the fixed texts, and then any text.
macro_rules! property {
    ($name:ident, $assert:ident, $typings:expr) => {
        #[test]
        fn $name() {
            for (text, lists, answer) in &*TEXTS {
                for typing in $typings {
                    $assert(typing, text, lists, answer);
                }
            }
            proptest!(|((text, first) in any_text())| {
                for typing in $typings {
                    $assert(typing, &text, &lists(), &answer_from(&text, first));
                }
            });
        }
    };
}

property!(
    full_width_letters_and_digits_say_the_same,
    assert_the_same,
    [IN_FULL_WIDTH]
);
property!(unseen_signs_say_nothing, assert_the_same, [WITH_UNSEEN_SIGNS]);
property!(two_spaces_and_a_tab_are_one_space, assert_the_same, WITH_OTHER_SPACES);
property!(
    a_space_or_a_line_end_after_the_text_says_nothing,
    assert_the_same,
    WITH_A_SPACE_AFTER_IT
);
property!(
    a_full_stop_after_the_text_never_makes_it_surer,
    assert_the_same_or_asked,
    [WITH_A_FULL_STOP]
);
property!(capitals_never_make_it_surer, assert_the_same_or_asked, [IN_CAPITALS]);

#[test]
fn pesos_after_a_number_hide_no_number() {
    for (text, lists, _) in &*TEXTS {
        assert_pesos_hide_nothing(text, lists);
    }
    proptest!(|((text, _) in any_text())| {
        assert_pesos_hide_nothing(&text, &lists());
    });
}
