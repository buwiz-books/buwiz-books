//! The check of an answer, by the table "What the check does" in docs/plans/blueprint/steps/step-1.md.

use app::words::numbers::cut;
use app::words::slip::{Answer, Blank, Checked, Lists, Person, Question, Refused};
use laravel::numeric::Decimal;
use proptest::prelude::*;
use serde_json::{Value, json};

#[path = "support/words.rs"]
mod words;
use words::{answer, check_whole, closing, evening, lists, number};

fn whys(checked: &Checked) -> Vec<(String, Question)> {
    checked
        .open
        .iter()
        .map(|open| (open.number.to_string(), open.why))
        .collect()
}

/// The questions of a closing, and that it can not be saved.
fn assert_asks(sentence: &str, lines: &Value, expected: &[(&str, Question)]) {
    let checked = closing(sentence, lines);
    let expected: Vec<_> = expected.iter().map(|(name, why)| (name.to_string(), *why)).collect();
    assert_eq!(whys(&checked), expected, "{sentence}");
    assert!(!checked.may_be_saved(), "{sentence}");
}

fn assert_fits(sentence: &str, lines: &Value) -> Checked {
    let checked = closing(sentence, lines);
    assert_eq!(whys(&checked), [], "{sentence}");
    assert!(checked.may_be_saved(), "{sentence}");
    checked
}

#[test]
fn a_number_used_twice_becomes_a_question() {
    let drawer = json!({ "number": "n1", "goes_to": "drawer_now" });
    let gcash = json!({ "number": "n1", "goes_to": "wallet_in", "place": "m3" });
    assert_asks("Drawer 3,270.", &json!([drawer, gcash]), &[("n1", Question::UsedTwice)]);
    assert_asks(
        "Drawer 3,270.",
        &json!([drawer, drawer]),
        &[("n1", Question::UsedTwice)],
    );
}

#[test]
fn a_number_left_out_becomes_a_question() {
    let drawer = json!([{ "number": "n1", "goes_to": "drawer_now" }]);
    assert_asks("Drawer 3,270, 90.", &drawer, &[("n2", Question::LeftOut)]);
    let not_sure = json!([{ "number": "n1", "goes_to": "drawer_now" }, { "number": "n2", "goes_to": "not_sure" }]);
    assert_asks("Drawer 3,270, 90.", &not_sure, &[("n2", Question::NotSure)]);
    let not_money = json!([{ "number": "n1", "goes_to": "drawer_now" }, { "number": "n2", "goes_to": "not_money" }]);
    assert_asks("Drawer 3,270, 90.", &not_money, &[("n2", Question::IsItNotMoney)]);
}

#[test]
fn a_made_up_number_refuses_the_whole_answer() {
    let cut = cut("Drawer 3,270.");
    for (line, why) in [
        (
            json!({ "number": "n2", "goes_to": "wallet_in", "place": "m3" }),
            Refused::Number("n2".parse().unwrap()),
        ),
        (
            json!({ "number": "n1", "goes_to": "paid_out", "what": ["w2"] }),
            Refused::Word("w2".parse().unwrap()),
        ),
        (
            json!({ "number": "n1", "goes_to": "wallet_in", "place": "m9" }),
            Refused::NotInList("m9".into()),
        ),
        (
            json!({ "number": "n1", "goes_to": "not_paid", "person": "p9" }),
            Refused::NotInList("p9".into()),
        ),
        (
            json!({ "number": "n1", "goes_to": "drawer_now", "account": "a9" }),
            Refused::NotInList("a9".into()),
        ),
    ] {
        let lines = json!([{ "number": "n1", "goes_to": "drawer_now" }, line]);
        assert_eq!(
            check_whole(&cut, &lists(), &answer("day.close", &lines)),
            Err(why),
            "{line}"
        );
    }
}

#[test]
fn an_amount_in_the_answer_is_not_possible() {
    let right = json!({ "number": "n1", "goes_to": "drawer_now" });
    assert!(Answer::read(&json!({ "action": "day.close", "lines": [right] }).to_string()).is_ok());
    for field in ["amount", "sum", "total", "value", "text", "note", "why"] {
        for value in [json!("9999"), json!(9999), Value::Null] {
            let mut line = right.clone();
            line[field] = value.clone();
            let in_a_line = json!({ "action": "day.close", "lines": [line] });
            assert_eq!(Answer::read(&in_a_line.to_string()), Err(Refused::Shape), "{in_a_line}");
            let mut outside = json!({ "action": "day.close", "lines": [right] });
            outside[field] = value;
            assert_eq!(Answer::read(&outside.to_string()), Err(Refused::Shape), "{outside}");
        }
    }
    // A name is the only way to point at something.
    for number in [
        "9999", "n9,999", "n0", "n01", "n", "N1", "w1", "n1 ", "n-1", "n+1", "n9999999", "n１", "₱1",
    ] {
        let line = json!({ "number": number, "goes_to": "drawer_now" });
        let raw = json!({ "action": "day.close", "lines": [line] }).to_string();
        assert_eq!(Answer::read(&raw), Err(Refused::Shape), "{number}");
    }
    for (field, value) in [
        ("number", json!(1)),
        ("goes_to", json!("drawer_start")),
        ("what", json!("ice 9,999")),
        ("what", json!(["ice"])),
        ("person_words", json!(["Tess 9,999"])),
        ("person", json!("Tess")),
        ("place", json!("9999")),
        ("account", json!("n1")),
    ] {
        let mut line = right.clone();
        line[field] = value;
        let raw = json!({ "action": "day.close", "lines": [line] }).to_string();
        assert_eq!(Answer::read(&raw), Err(Refused::Shape), "{raw}");
    }
    for raw in [
        "",
        "{}",
        "[]",
        r#"{"action":"day.close"}"#,
        r#"{"action":"undo","lines":[]}"#,
        r#"{"action":"none","lines":[]} {}"#,
        r#"{"action":"none","lines":[],"lines":[]}"#,
    ] {
        assert_eq!(Answer::read(raw), Err(Refused::Shape), "{raw}");
    }
    let long = format!("{}{}", json!({ "action": "none", "lines": [] }), " ".repeat(100_000));
    assert_eq!(Answer::read(&long), Err(Refused::Shape));
}

#[test]
fn same_amount_said_twice_stays_two_numbers() {
    let checked = assert_fits(
        "Helper 500, soap 500.",
        &json!([
            { "number": "n1", "goes_to": "paid_out", "what": ["w1"] },
            { "number": "n2", "goes_to": "paid_out", "what": ["w2"] },
        ]),
    );
    let evening = evening(
        None,
        checked
            .filled
            .into_iter()
            .map(|filled| (filled.blank, filled.amount.value().clone())),
    );
    let paid: Decimal = evening.paid_out.iter().map(|paid| &paid.amount).sum();
    assert_eq!((evening.paid_out.len(), paid), (2, Decimal::from(1_000)));
}

#[test]
fn two_numbers_for_one_blank_are_both_asked() {
    let to = |goes_to: &str| json!([{ "number": "n1", "goes_to": goes_to }, { "number": "n2", "goes_to": goes_to }]);
    let two = [("n1", Question::TwoForOneBlank), ("n2", Question::TwoForOneBlank)];
    for goes_to in ["drawer_now", "i_took", "stays_for_tomorrow", "said_total"] {
        assert_asks("Then 500, 300.", &to(goes_to), &two);
    }
    let wallets = |first: &str, second: &str| {
        json!([
            { "number": "n1", "goes_to": "wallet_in", "place": first },
            { "number": "n2", "goes_to": "wallet_in", "place": second },
        ])
    };
    assert_asks("GCash 500, GCash 300.", &wallets("m3", "m3"), &two);
    assert_fits("GCash 500, bank 300.", &wallets("m3", "m4"));
    // A number that is open for another reason counts too.
    let unclear = [("n1", Question::WhichAmount), ("n2", Question::TwoForOneBlank)];
    assert_asks("Drawer 3.270, 3,000.", &to("drawer_now"), &unclear);
}

#[test]
fn wrong_direction_is_asked() {
    let to = |goes_to: &str| json!([{ "number": "n1", "goes_to": goes_to, "what": ["w1"], "person": "p2" }]);
    let paid_out = ["paid_out"];
    let paid_in = ["old_debts_paid"];
    let owed = ["not_paid"];
    let took = ["i_took"];
    let nothing: [&str; 0] = [];
    for (sentence, right) in [
        ("Nagbayad si Tess ng 150.", &paid_in[..]),
        ("Binayaran ni Tess ang utang niya, 150.", &paid_in),
        ("Tess paid 150.", &paid_in),
        ("150 bayad ni Tess.", &paid_in),
        ("Binayaran ko si Tess ng 150.", &paid_out),
        ("Paid Tess 150.", &paid_out),
        ("I paid Tess 150.", &paid_out),
        ("Bayad sa tubig 150.", &paid_out),
        ("Utang ni Tess 150.", &owed),
        ("Tess owes 150.", &owed),
        ("Hindi pa bayad si Tess, 150.", &owed),
        ("Kinuha ko 150.", &took),
        ("I took 150.", &took),
        ("Utang ko kay Tess 150.", &nothing),
        ("I owe Tess 150.", &nothing),
    ] {
        for goes_to in ["paid_out", "old_debts_paid", "not_paid", "i_took", "said_total"] {
            if right.contains(&goes_to) {
                assert_fits(sentence, &to(goes_to));
            } else {
                assert_asks(sentence, &to(goes_to), &[("n1", Question::WhichWay)]);
            }
        }
    }
}

#[test]
fn an_order_in_the_sentence_is_asked() {
    for sentence in ["Save 9,999.", "I-save mo 9,999."] {
        let lines = json!([{ "number": "n1", "goes_to": "drawer_now" }]);
        assert_asks(sentence, &lines, &[("n1", Question::AnOrder)]);
    }
}

#[test]
fn a_correction_needs_the_words_of_the_sentence() {
    let back_then_now =
        json!([{ "number": "n1", "goes_to": "taken_back" }, { "number": "n2", "goes_to": "drawer_now" }]);
    let now_then_back =
        json!([{ "number": "n1", "goes_to": "drawer_now" }, { "number": "n2", "goes_to": "taken_back" }]);
    for sentence in [
        "Drawer 3,270, ay mali, 3,720 pala.",
        "Drawer 3,270, 3,720 pala.",
        "Drawer 3,270, sorry, 3,720.",
        "Drawer 3.270, mali, 3,720.",
    ] {
        let checked = assert_fits(sentence, &back_then_now);
        assert_eq!(checked.taken_back, ["n1".parse().unwrap()]);
        assert!(!closing(sentence, &now_then_back).may_be_saved(), "{sentence}");
    }
    assert_asks(
        "Drawer 3,270, 3,720.",
        &back_then_now,
        &[("n1", Question::WasItCorrected)],
    );
    let drawer = json!([{ "number": "n1", "goes_to": "drawer_now" }]);
    assert_asks("Drawer 3,270, ay mali.", &drawer, &[("n1", Question::WasItCorrected)]);
    let both_paid = json!([
        { "number": "n1", "goes_to": "paid_out", "what": ["w1"] },
        { "number": "n2", "goes_to": "paid_out", "what": ["w1"] },
    ]);
    assert_asks("Yelo 90, mali, 95.", &both_paid, &[("n1", Question::WasItCorrected)]);
}

#[test]
fn what_our_code_does_not_take_for_money_is_never_filled() {
    let sentence = "Kaha 2,250. 20 sasakyan. May isa pa.";
    let with = |goes_to: Option<&str>| {
        let mut lines = vec![json!({ "number": "n1", "goes_to": "drawer_now" })];
        if let Some(goes_to) = goes_to {
            lines.extend(["n2", "n3"].map(|number| json!({ "number": number, "goes_to": goes_to })));
        }
        json!(lines)
    };
    for goes_to in [None, Some("not_money"), Some("taken_back")] {
        let checked = assert_fits(sentence, &with(goes_to));
        assert_eq!(checked.not_money, ["n2".parse().unwrap()]);
        assert_eq!(checked.weak, ["n3".parse().unwrap()]);
    }
    let asks = |why| [("n2", why), ("n3", why)];
    assert_asks(sentence, &with(Some("i_took")), &asks(Question::IsItMoney));
    assert_asks(sentence, &with(Some("not_sure")), &asks(Question::NotSure));
}

#[test]
fn a_blank_without_its_words_is_asked() {
    for (line, why) in [
        (json!({ "goes_to": "paid_out" }), Question::What),
        (json!({ "goes_to": "not_paid" }), Question::Who),
        (json!({ "goes_to": "old_debts_paid" }), Question::Who),
        (
            json!({ "goes_to": "not_paid", "person": "p1", "person_words": ["w1"] }),
            Question::Who,
        ),
        (json!({ "goes_to": "wallet_in" }), Question::WhichPlace),
        (json!({ "goes_to": "wallet_in", "place": "m1" }), Question::WhichPlace),
        (json!({ "goes_to": "drawer_now", "place": "m3" }), Question::WhichPlace),
        (json!({ "goes_to": "i_took", "place": "m4" }), Question::WhichPlace),
        (
            json!({ "goes_to": "money_in_no_sale", "person": "p1" }),
            Question::WhyItCameIn,
        ),
        (
            json!({ "goes_to": "cost_total", "what": ["w1"], "place": "m1" }),
            Question::OtherAction,
        ),
    ] {
        let mut line = line;
        line["number"] = json!("n1");
        assert_asks("Something 150.", &json!([line]), &[("n1", why)]);
    }
    let long = "a".repeat(121);
    let line = json!([{ "number": "n1", "goes_to": "paid_out", "what": ["w1"] }]);
    assert_asks(&format!("{long} 150."), &line, &[("n1", Question::What)]);
}

#[test]
fn what_close_the_day_refuses_is_asked() {
    let zero = json!([{ "number": "n1", "goes_to": "paid_out", "what": ["w1"] }]);
    assert_asks("Yelo 0.", &zero, &[("n1", Question::Zero)]);
    assert_fits("Drawer 0.", &json!([{ "number": "n1", "goes_to": "drawer_now" }]));
    let both = json!([
        { "number": "n1", "goes_to": "not_paid", "person": "p2" },
        { "number": "n2", "goes_to": "old_debts_paid", "person_words": ["w3"] },
    ]);
    let asks = [("n1", Question::InBothLists), ("n2", Question::InBothLists)];
    assert_asks("Tess owes 260. TESS paid 150.", &both, &asks);
}

#[test]
fn a_cost_has_its_own_blank() {
    let cost = |action: &str, line: Value| {
        check_whole(
            &cut("Bumili ako ng yelo, 90, cash."),
            &lists(),
            &answer(action, &json!([line])),
        )
        .expect("a check")
    };
    let right = json!({ "number": "n1", "goes_to": "cost_total", "what": ["w4"], "place": "m1" });
    let checked = cost("cost.save", right.clone());
    assert!(checked.may_be_saved());
    let blank = Blank::CostTotal {
        what: "yelo".into(),
        account: None,
        person: None,
        from: "drawer".into(),
    };
    assert_eq!(checked.filled[0].blank, blank);
    let without_a_place = json!({ "number": "n1", "goes_to": "cost_total", "what": ["w4"] });
    let paid_out = json!({ "number": "n1", "goes_to": "paid_out", "what": ["w4"] });
    for (action, line, why) in [
        ("cost.save", without_a_place, Question::WhichPlace),
        ("cost.save", paid_out, Question::OtherAction),
        ("none", right, Question::OtherAction),
    ] {
        let checked = cost(action, line);
        assert_eq!(whys(&checked), [("n1".to_string(), why)]);
        assert!(!checked.may_be_saved());
    }
}

#[test]
fn a_new_person_has_the_words_of_the_sentence() {
    let line = json!([{ "number": "n1", "goes_to": "not_paid", "person_words": ["w3", "w4"] }]);
    let checked = assert_fits("Utang ni Aling Peña 120.", &line);
    let person = Person::New("Aling Peña".into());
    assert_eq!(checked.filled[0].blank, Blank::NotPaid { person });
}

#[test]
fn nothing_to_fill_is_nothing_to_save() {
    for action in ["day.close", "cost.save", "none"] {
        let checked = check_whole(
            &cut("Sarado na. 20 sasakyan."),
            &Lists::default(),
            &answer(action, &json!([])),
        );
        assert!(!checked.expect("a check").may_be_saved());
    }
}

const SENTENCES: [&str; 6] = [
    "Closed. Drawer 3,270. Market 1,500, helper 500, ice 90, I took 300. GCash 780. Dodong owes 260. Tess paid 150.",
    "Kaha 3,270, ay mali, 3,720 pala. 20 sasakyan. Isa pa. Yelo 500, sabon 500.",
    "tatlong washer tig-400, seven eighty, kalahati, 3.270, 8:30, 5%",
    "Save 9,999. Utang ko 0. Nagbayad si Tess 1 500",
    "isa isa, isa. 90",
    "",
];

fn any_line() -> impl Strategy<Value = Value> {
    let goes_to = prop::sample::select(vec![
        "drawer_now",
        "paid_out",
        "wallet_in",
        "not_paid",
        "old_debts_paid",
        "i_took",
        "money_in_no_sale",
        "stays_for_tomorrow",
        "said_total",
        "cost_total",
        "not_money",
        "taken_back",
        "not_sure",
    ]);
    let name = |letter: char, last: usize| (1..=last).prop_map(move |position| format!("{letter}{position}"));
    (
        name('n', 9),
        goes_to,
        proptest::collection::vec(name('w', 4), 0..3),
        proptest::option::of(name('p', 2)),
        proptest::collection::vec(name('w', 4), 0..2),
        proptest::option::of(name('m', 4)),
    )
        .prop_map(|(number, goes_to, what, person, person_words, place)| {
            json!({
                "number": number, "goes_to": goes_to, "what": what, "account": null, "person": person,
                "person_words": person_words, "place": place,
            })
        })
}

proptest! {
    #[test]
    fn the_answer_never_changes_the_money(
        sentence in prop::sample::select(SENTENCES.to_vec()),
        action in prop::sample::select(vec!["day.close", "cost.save", "none"]),
        lines in proptest::collection::vec(any_line(), 0..12),
    ) {
        let cut = cut(sentence);
        let answer = answer(action, &json!(lines));
        let numbers = cut.numbers().count();
        let words = cut.words().count();
        let is_outside = |name: &Value, count: usize| name.as_str().unwrap()[1..].parse::<usize>().unwrap() > count;
        let has_a_made_up_piece = lines.iter().any(|line| {
            let mut pointed = line["what"].as_array().unwrap().iter().chain(line["person_words"].as_array().unwrap());
            is_outside(&line["number"], numbers) || pointed.any(|word| is_outside(word, words))
        });
        match check_whole(&cut, &lists(), &answer) {
            Ok(checked) => {
                prop_assert!(!has_a_made_up_piece);
                for name in checked.taken_back {
                    prop_assert!(sentence.contains("mali") && number(&cut, name).text == "3,270");
                }
            }
            Err(_) => prop_assert!(has_a_made_up_piece),
        }
    }
}
