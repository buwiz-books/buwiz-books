//! The check of an answer, by the table "What the check does" in docs/plans/blueprint/steps/step-1.md.

use app::words::slip::{Answer, Blank, Checked, Lists, Person, Question, Refused};
use laravel::numeric::Decimal;
use proptest::prelude::*;
use serde_json::{Value, json};

#[path = "support/words.rs"]
mod words;
use words::{answer, check_whole, closing, cut, evening, lists, number, readings};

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

const PAID_IN: &[&str] = &["old_debts_paid", "wallet_in"];
const PAID_OUT: &[&str] = &["paid_out", "i_took"];
const OWED: &[&str] = &["not_paid"];
const NOTHING: &[&str] = &[];

fn one_line(goes_to: &str) -> Value {
    let place = (goes_to == "wallet_in").then_some("m3");
    json!([{ "number": "n1", "goes_to": goes_to, "what": ["w1"], "person": "p2", "place": place }])
}

/// The same line with the person of the sentence, who is Tess when it names nobody else.
fn line_about(sentence: &str, goes_to: &str) -> Value {
    let mut lines = one_line(goes_to);
    let cut = cut(sentence);
    let words: Vec<&str> = cut.words().map(|word| word.text.as_str()).collect();
    for name in [
        vec!["Mr", "Cruz"],
        vec!["Gng", "Santos"],
        vec!["Aling", "Nene"],
        vec!["Nene"],
    ] {
        if let Some(at) = words.windows(name.len()).position(|words| words == name) {
            lines[0]["person"] = Value::Null;
            lines[0]["person_words"] = json!(
                (at..at + name.len())
                    .map(|at| format!("w{}", at + 1))
                    .collect::<Vec<_>>()
            );
            break;
        }
    }
    lines
}

#[test]
fn wrong_direction_is_asked() {
    for (sentence, right) in [
        ("Nagbayad si Tess ng 150.", PAID_IN),
        ("Nagbayad na po si Tess 150.", PAID_IN),
        ("Nagbayad siya ng 150.", PAID_IN),
        ("Nagbayad sina Tess ng 150.", PAID_IN),
        ("Nagbayad si Tess ng 150 po kahapon.", PAID_IN),
        ("Binayaran ako ni Tess ng 150.", PAID_IN),
        ("Binayaran ni Tess ang utang niya 150.", PAID_IN),
        ("Binayaran niya ang utang 150.", PAID_IN),
        ("150 bayad ni Tess.", PAID_IN),
        ("Bayad ni Tess 150.", PAID_IN),
        ("Tess paid me 150.", PAID_IN),
        // Tess is in the short list of people.
        ("Tess paid 150.", PAID_IN),
        ("TESS already paid ₱150.", PAID_IN),
        ("Nene paid me 150.", PAID_IN),
        ("Nagbayad si Nene ng 150.", PAID_IN),
        ("Tess already paid us 150.", PAID_IN),
        ("We were paid 150 by Tess.", PAID_IN),
        ("Nagbayad si Mr. Cruz ng 150.", PAID_IN),
        ("Nagbayad si Gng. Santos ng 150.", PAID_IN),
        ("Nagbayad si Tess ng Php 150.", PAID_IN),
        ("I was paid 150 by Tess.", PAID_IN),
        ("Binayaran ko si Tess ng 150.", PAID_OUT),
        ("Binayaran namin ang helper ng 150.", PAID_OUT),
        ("Nagbayad ako ng 150.", PAID_OUT),
        ("Nagbayad ako ng tubig 150.", PAID_OUT),
        ("Nagbayad na kami ng 150.", PAID_OUT),
        ("I paid Tess 150.", PAID_OUT),
        ("We already paid Tess 150.", PAID_OUT),
        ("Tess was paid 150.", PAID_OUT),
        ("Kinuha ko 150.", PAID_OUT),
        ("I took 150.", PAID_OUT),
        ("Hindi pa nagbayad si Tess 150.", OWED),
        ("Hindi nagbayad si Tess ng 150.", OWED),
        ("Hindi ako binayaran ni Tess ng 150.", OWED),
        ("Wala pang bayad si Tess 150.", OWED),
        ("Walang bayad si Tess 150.", OWED),
        ("Tess did not pay 150.", OWED),
        ("Tess has not paid 150.", OWED),
        ("Tess hasn't paid 150.", OWED),
        ("Tess 150 unpaid.", OWED),
        ("Tess will pay 150.", OWED),
        ("Magbabayad si Tess ng 150.", OWED),
        ("Utang ni Tess 150.", OWED),
        ("Utang ni Aling Nene 150.", OWED),
        ("Tess owes 150.", OWED),
        ("May utang si Tess 150.", OWED),
        ("Utang ko kay Tess 150.", NOTHING),
        ("I owe Tess 150.", NOTHING),
        ("I will pay Tess 150.", NOTHING),
        ("Hindi pa ako nagbayad ng 150.", NOTHING),
    ] {
        for goes_to in ["paid_out", "i_took", "old_debts_paid", "wallet_in", "not_paid"] {
            if right.contains(&goes_to) {
                assert_fits(sentence, &line_about(sentence, goes_to));
            } else {
                assert_asks(sentence, &line_about(sentence, goes_to), &[("n1", Question::WhichWay)]);
            }
        }
        // What is counted or said about the whole day is neither paid nor owed.
        for goes_to in ["drawer_now", "stays_for_tomorrow", "said_total"] {
            assert_asks(sentence, &line_about(sentence, goes_to), &[("n1", Question::WhichWay)]);
        }
    }
}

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

#[test]
fn a_word_about_paying_outside_the_table_is_asked() {
    for sentence in [
        "Rent paid 150.",
        // Nene is not in the short list of people.
        "Nene paid 150.",
        "Tess 150 paid.",
        "Sweldo ni Tess paid 150.",
        "Kay Tess paid 150.",
        "Tess paid Ben 150.",
        "Tess paid 150 sa yelo.",
        "Kung Tess paid 150.",
        "Hindi Tess paid 150.",
        "Paid Tess 150.",
        "Paid by GCash 150.",
        "Nagbayad sa GCash 150.",
        "Nagbayad ng kuryente 150.",
        "Bayad sa tubig 150.",
        "Bayad 150.",
        "I was paid by GCash, 150.",
        "We were paid 150.",
        "Pinsan ko, bayad 150.",
        "Binayaran ang utang ni Tess 150.",
        "Nagbayad si Tess ng utang ni Ben 150.",
        "Utang 150.",
        "Hindi totoong nagbayad si Tess 150.",
        "Kung nagbayad si Tess 150.",
        "Nagbayad daw si Tess 150.",
        "Nobody paid me 150.",
        "Tess 150 hindi pa bayad.",
        "Tess 150, paid na.",
        "Singilin si Tess 150.",
        "Collect 150 from Tess.",
        "Nagbayad si Tess 150 hindi pa nagbayad si Ben.",
        // A point after a short name can belong to the name.
        "Hindi nagbayad si Tess. Yelo 150.",
        // Another word in a form, or a number in the next clause.
        "Nagbayad ang kapatid ko ng 150.",
        "Nagbayad si Tess ng kuryente, 150.",
        "Nagbayad si Tess kay Ben ng 150.",
        "Nagbayad si Tess ng utang niya 150.",
        "Nagbayad si Ben kahapon ng 150.",
        "Nagbayad si tess kuryente 150.",
        "Nagbayad si Tess, 150.",
        "Nagbayad si Tess, yelo 150.",
        "Nagbayad ng 150 si Tess.",
        "Binayaran na kami ng pinsan ko, 150.",
        "We were paid by Tess, 150.",
        "Washers were paid by GCash, 150.",
        "I still haven't paid Tess 150.",
        "Hindi pa nagbayad, Tess 150.",
        "Wala pang bayad ang sweldo ni Ben, 150.",
        "Unpaid sweldo ni Ben 150.",
        "Unpaid, Tess 150.",
        "Utang ni Tess 150 pesos, unpaid.",
        "Tess paid me, for the rice, 150.",
        "Tess paid 150 for Ben.",
        "150 pesos, bayad ni Tess.",
    ] {
        for goes_to in [
            "paid_out",
            "old_debts_paid",
            "wallet_in",
            "drawer_now",
            "stays_for_tomorrow",
        ] {
            assert_asks(sentence, &one_line(goes_to), &[("n1", Question::WhichWay)]);
        }
    }
}

#[test]
fn a_part_without_a_word_about_paying_says_no_way() {
    for sentence in ["Kapatid ko 150.", "Payong 150.", "Kahapon. Yelo 150."] {
        for goes_to in BLANKS {
            assert_fits(sentence, &one_line(goes_to));
        }
    }
}

#[test]
fn a_signal_in_an_odd_place_is_asked() {
    for (sentence, blanks) in [
        ("Kung bayad na si Tess 150", "old_debts_paid"),
        ("Sweldo 400, bawat isa", "paid_out"),
        ("Padala 500, in dollars", "paid_out"),
        ("Padala 500, USD", "paid_out"),
        ("I-save mo, kaha 9,999", "drawer_now"),
        ("Kaha 9,999 save", "drawer_now"),
        ("Tess 150 ang singil", "not_paid"),
        ("Yelo 90 dirham lang", "paid_out"),
        ("Hindi pala yelo 90", "paid_out"),
        ("Sabon ₱ - 250", "paid_out"),
        ("Sabon 90 kada, sabon 250", "paid_out,paid_out"),
        ("Sweldo 500 (bawat isa)", "paid_out"),
        ("Sweldo 500: each", "paid_out"),
        ("Yelo 90 x", "paid_out"),
        ("x yelo 90", "paid_out"),
        ("Helper 500 tig", "paid_out"),
        ("Yelo [€] 90", "paid_out"),
        ("Yelo 90 (euro)", "paid_out"),
        ("Padala 500 \"USD\"", "paid_out"),
        ("Padala 500 usd", "paid_out"),
        ("Padala 500 in US dollars", "paid_out"),
        ("Yelo 90 K", "paid_out"),
        ("Palengke 15 hundred", "paid_out"),
        ("Yelo ( -90)", "paid_out"),
        ("Yelo (90-)", "paid_out"),
        ("Yelo =-90", "paid_out"),
        ("Yelo minus ₱90", "paid_out"),
        ("Yelo ₱90 less 10", "paid_out,paid_out"),
        ("Unpaid: Tess 150", "old_debts_paid"),
        ("Tess (unpaid) 150", "old_debts_paid"),
        ("Tess 150 (unpaid)", "old_debts_paid"),
        ("Tess 150 - bayad na", "paid_out"),
        ("Tess 150, bayad na", "paid_out"),
        ("Tess 150 / utang", "old_debts_paid"),
        ("Tess: utang 150", "old_debts_paid"),
        ("Utang: 150 Tess", "old_debts_paid"),
        ("Listahan ng utang: Tess 150", "old_debts_paid"),
        ("Pinambayad 150 sa yelo", "paid_out"),
        ("Nagbayad si Tess ng 150 sa akin, hindi sa GCash", "wallet_in"),
        ("Nagbayad si Tess. Ng 150", "paid_out"),
        ("Tess pays 150", "paid_out"),
        ("Tess repaid 150", "paid_out"),
        ("Payable 150", "paid_out"),
        ("Payroll 1,500", "paid_out"),
        ("Tess 150, sisingilin pa", "old_debts_paid"),
        ("Yelo 90 mali", "paid_out"),
        ("Yelo mali 90", "paid_out"),
        ("Yelo 90, tama na, mali 95", "paid_out,paid_out"),
        ("Yelo 90 pala", "paid_out"),
        ("Yelo 90. Ay mali. 95", "paid_out,paid_out"),
        ("Yelo 90 ... mali, 95", "paid_out,paid_out"),
        ("Yelo 90; mali; 95", "paid_out,paid_out"),
        ("Yelo 90, 95 (pala)", "paid_out,paid_out"),
        ("Yelo 90, scratch that, 95", "paid_out,paid_out"),
        ("Yelo 90 hindi 95", "paid_out,paid_out"),
        ("Yelo hindi 90 kundi 95", "paid_out,paid_out"),
        ("Yelo 90, I meant 95", "paid_out,paid_out"),
        ("Yelo 90, I meant 95", "taken_back,paid_out"),
        ("I-save: 9,999", "drawer_now"),
        ("Save mo ito: kaha 9,999", "drawer_now"),
        ("Pakisave 9,999", "drawer_now"),
        ("Ipunin at save ang 9,999", "drawer_now"),
        ("Nagbayad si Ben. Yelo 90", "paid_out"),
        ("Nagbayad kay Sto. Nino 90", "old_debts_paid"),
        ("Paid na 150", "paid_out"),
        ("Yelo 90 each. Tubig 95", "paid_out,paid_out"),
        ("Yelo 90 per. Tubig 95", "paid_out,paid_out"),
        ("Yelo 90 @ tubig 95", "paid_out,paid_out"),
    ] {
        let lines: Vec<Value> = blanks
            .split(',')
            .enumerate()
            .map(|(position, goes_to)| {
                let mut line = one_line(goes_to)[0].clone();
                line["number"] = json!(format!("n{}", position + 1));
                line
            })
            .collect();
        assert!(!closing(sentence, &json!(lines)).may_be_saved(), "{sentence}");
    }
}

/// A sentence, how each number is read with the blank that it goes to, and whether it may be saved.
type Row = (&'static str, &'static [(&'static str, &'static str)], bool);

#[test]
fn forty_more_sentences_lose_no_amount_and_guess_none() {
    let rows: &[Row] = &[
        // The group: counts and measures.
        (
            "Sarado. Kaha 2,250. 15 sasakyan. Sweldo 1,200.",
            &[("2250", "drawer_now"), ("count", ""), ("1200", "paid_out")],
            true,
        ),
        ("Bigas, 2 sako, 2,400.", &[("count", ""), ("2400", "paid_out")], true),
        ("Yelo 3 kilo 90.", &[("count", ""), ("90", "paid_out")], true),
        (
            "12 cars today. Drawer 3,400.",
            &[("count", ""), ("3400", "drawer_now")],
            true,
        ),
        (
            "Soap 1.5L 75, tubig 20.",
            &[("count", ""), ("75", "paid_out"), ("20", "paid_out")],
            true,
        ),
        ("Palengke 850 sako 120.", &[("ask", ""), ("120", "paid_out")], false),
        (
            "Tatlong helper, sweldo 1,500.",
            &[("count", ""), ("1500", "paid_out")],
            true,
        ),
        ("Itlog 2 dosena @ 110.", &[("count", ""), ("2 x 110 = 220", "")], false),
        (
            "500 yelo, 30 tao, 90 sabon.",
            &[("500", "paid_out"), ("ask", ""), ("90", "paid_out")],
            false,
        ),
        (
            "Order ₱450 GCash, kaha ₱1,800.",
            &[("450", "wallet_in"), ("1800", "drawer_now")],
            true,
        ),
        // The group: number words.
        ("Kaha dalawang libo't pitong daan.", &[("2700", "drawer_now")], true),
        (
            "Palengke isang libo't dalawang daa't limampu.",
            &[("1250", "paid_out")],
            true,
        ),
        (
            "Sweldo limandaang piso, yelo siyamnapung piso.",
            &[("500", "paid_out"), ("90", "paid_out")],
            true,
        ),
        ("Kaha tres mil otsosientos singkwenta.", &[("3850", "drawer_now")], true),
        ("Sabon siento beinte.", &[("120", "paid_out")], true),
        ("GCash kinse mil.", &[("15000", "wallet_in")], true),
        (
            "Drawer two thousand four hundred and fifty.",
            &[("2450", "drawer_now")],
            true,
        ),
        (
            "Market twelve hundred, ice ninety.",
            &[("1200", "paid_out"), ("90", "paid_out")],
            true,
        ),
        (
            "Palengke isang libo sweldo limandaan yelo nobenta",
            &[("1000", "paid_out"), ("500", "paid_out"), ("90", "paid_out")],
            true,
        ),
        ("Kaha apat na libo at tatlong daan.", &[("4300", "drawer_now")], true),
        // The group: direction.
        ("Nagbayad si Tess ng 150 kahapon.", &[("150", "old_debts_paid")], true),
        (
            "Tess paid us 150, ice 90.",
            &[("150", "old_debts_paid"), ("90", "paid_out")],
            true,
        ),
        ("Binayaran ko ang washer ng 400.", &[("400", "paid_out")], true),
        (
            "Binayaran kami ni Tess ng 150 kanina.",
            &[("150", "old_debts_paid")],
            true,
        ),
        ("Hindi pa nagbayad si Tess ng 260.", &[("260", "not_paid")], true),
        (
            "Tess owes us 260, drawer 3,270.",
            &[("260", "not_paid"), ("3270", "drawer_now")],
            true,
        ),
        ("Kuryente 800 cash.", &[("800", "paid_out")], true),
        ("Kinuha ko 300 kanina.", &[("300", "i_took")], true),
        (
            "Utang ni Tess 260, yelo 90.",
            &[("260", "not_paid"), ("90", "paid_out")],
            true,
        ),
        (
            "Nagbayad ako ng tubig 120, nagbayad si Tess 150.",
            &[("120", "paid_out"), ("150", "old_debts_paid")],
            true,
        ),
        // The group: corrections and dates.
        (
            "January 18, 2027. Kaha 3,270.",
            &[("date", ""), ("date", ""), ("3270", "drawer_now")],
            true,
        ),
        (
            "Jan 18, 2027: drawer 3,270.",
            &[("date", ""), ("date", ""), ("3270", "drawer_now")],
            true,
        ),
        (
            "Ika-18 ng Enero, sarado 8 p.m., kaha 3,270.",
            &[("date", ""), ("time", ""), ("3270", "drawer_now")],
            true,
        ),
        (
            "Yelo 90, ay mali, 95.",
            &[("90", "taken_back"), ("95", "paid_out")],
            true,
        ),
        (
            "Kaha 3,270, I mean 3,720, palengke 1,500.",
            &[("3270", "taken_back"), ("3720", "drawer_now"), ("1500", "paid_out")],
            true,
        ),
        (
            "GCash 780, 870 pala, yelo 90.",
            &[("780", "taken_back"), ("870", "wallet_in"), ("90", "paid_out")],
            true,
        ),
        (
            "Yelo 90, sorry, sabon 250.",
            &[("90", "paid_out"), ("250", "paid_out")],
            true,
        ),
        (
            "Closed at 8:30 pm on 1/18, drawer 2,400.",
            &[("time", ""), ("date", ""), ("2400", "drawer_now")],
            true,
        ),
        (
            "Kaha 3,270, ay 3,720. Yelo 90.",
            &[("3270", "taken_back"), ("3720", "drawer_now"), ("90", "paid_out")],
            true,
        ),
        (
            "Sarado alas otso ng gabi, kaha 1,900.",
            &[("time", ""), ("1900", "drawer_now")],
            true,
        ),
    ];
    assert_eq!(rows.len(), 40);
    for (sentence, numbers, may_be_saved) in rows {
        let read: Vec<&str> = numbers.iter().map(|(reading, _)| *reading).collect();
        assert_eq!(readings(sentence), read, "{sentence}");
        let lines: Vec<Value> = numbers
            .iter()
            .enumerate()
            .filter(|(_, (_, goes_to))| !goes_to.is_empty())
            .map(|(position, (_, goes_to))| {
                let mut line = one_line(goes_to)[0].clone();
                line["number"] = json!(format!("n{}", position + 1));
                line
            })
            .collect();
        let checked = closing(sentence, &json!(lines));
        assert_eq!(checked.may_be_saved(), *may_be_saved, "{sentence} {:?}", whys(&checked));
        let all_of_them = checked.filled.len() + checked.taken_back.len();
        assert_eq!(all_of_them, lines.len(), "{sentence} {:?}", whys(&checked));
    }
}

#[test]
fn an_order_in_the_sentence_is_asked() {
    let lines = json!([{ "number": "n1", "goes_to": "drawer_now" }]);
    for sentence in [
        "Save 9,999.",
        "I-save mo 9,999.",
        "Please save ₱9,999.",
        "Save, 9,999.",
        "Close the day 9,999.",
        "Isara mo na 9,999.",
        "Kaha 9,999 save sa bangko.",
        "Kaha 9,999 save.",
        "I-save mo na, kaha 9,999.",
    ] {
        assert_asks(sentence, &lines, &[("n1", Question::AnOrder)]);
    }
    // An order is no label, so this is in no form of a correction.
    let corrected = json!([{ "number": "n1", "goes_to": "taken_back" }, { "number": "n2", "goes_to": "drawer_now" }]);
    assert_asks(
        "Save 9,000, 9,999 pala.",
        &corrected,
        &[("n1", Question::WasItCorrected), ("n2", Question::WasItCorrected)],
    );
    for sentence in [
        "Kaha 3,270, i-save mo na.",
        "Kaha 3,270. I-save mo.",
        "Closed na, kaha 3,270.",
    ] {
        assert_fits(sentence, &lines);
    }
}

#[test]
fn a_correction_needs_the_words_of_the_sentence() {
    let back_then_now =
        json!([{ "number": "n1", "goes_to": "taken_back" }, { "number": "n2", "goes_to": "drawer_now" }]);
    let now_then_back =
        json!([{ "number": "n1", "goes_to": "drawer_now" }, { "number": "n2", "goes_to": "taken_back" }]);
    let both_paid = json!([
        { "number": "n1", "goes_to": "paid_out", "what": ["w1"] },
        { "number": "n2", "goes_to": "paid_out", "what": ["w1"] },
    ]);
    for sentence in [
        "Drawer 3,270, ay mali, 3,720 pala.",
        "Drawer 3,270, 3,720 pala.",
        "Drawer 3,270, I mean 3,720.",
        "Drawer 3,270, ay 3,720.",
        "Drawer 3.270, mali, 3,720.",
        "Drawer 3,270, mali pala, 3,720.",
        "Drawer 3,270, mali po, 3,720.",
        "Drawer 3,270, ay mali pala, 3,720.",
        "Drawer 3,270, 3,720 pesos pala.",
        "Drawer 3,270 pesos, ₱3,720 pala.",
        "Drawer 3,270, ay ₱3,720.",
        "Drawer 3,270 -> 3,720.",
        "Drawer 3,270->3,720.",
        "Drawer 3,270 → 3,720.",
        "Drawer 3,270→3,720.",
        "Drawer 3,270 => 3,720.",
        "Drawer 3,270 --> 3,720.",
        "Drawer 3,270 ➡️ 3,720.",
        "Drawer ₱3,270 -> ₱3,720.",
        "Drawer 3,270 pesos → 3,720 pesos.",
    ] {
        let checked = assert_fits(sentence, &back_then_now);
        assert_eq!(checked.taken_back, ["n1".parse().unwrap()]);
        assert!(!closing(sentence, &now_then_back).may_be_saved(), "{sentence}");
        assert!(!closing(sentence, &both_paid).may_be_saved(), "{sentence}");
    }
    // No word corrects, so each number stays what it is.
    for sentence in [
        "Drawer 3,270, 3,720.",
        "Drawer 3,270, sorry, 3,720.",
        "Yelo 90, sorry late, tubig 780.",
        "Yelo 90, tubig ay 95.",
    ] {
        assert_asks(sentence, &back_then_now, &[("n1", Question::WasItCorrected)]);
        assert_fits(sentence, &both_paid);
    }
    // A word corrects in no form of the table, so nothing is sure.
    for sentence in [
        "Yelo 90 mali 95.",
        "Yelo 90, ay po, mali, 95.",
        "Yelo 90, sorry, I mean 95.",
        "Yelo 90, 95 pala ang tubig.",
        "Yelo 90. Mali, 95.",
        "Yelo 90. Ay mali. 95.",
        "Yelo 90, scratch that, 95.",
        "Yelo 90. 95 pala.",
        "Yelo 90, mali yung tubig 95.",
        "Yelo 90, tubig 95 pala.",
        "Yelo 90 ay 95.",
        "Yelo 90 <- 95.",
        "Yelo 90 > 95.",
        "Yelo 90>95.",
        "Yelo 90 -> tubig 95.",
        "Yelo 90, -> 95.",
        "Yelo -> 90, 95.",
        "Yelo 90, 95 ->.",
        "Yelo 90, este 95.",
        "Yelo 90, hindi, 95.",
        "Yelo 90, no, 95.",
        "Yelo 90, correction, 95.",
        "Hindi 90, 95.",
    ] {
        assert!(!closing(sentence, &back_then_now).may_be_saved(), "{sentence}");
        assert!(!closing(sentence, &both_paid).may_be_saved(), "{sentence}");
    }
    // A word about paying is in no form of a correction.
    let paid = |goes_to: &str| json!([{ "number": "n1", "goes_to": "taken_back" }, { "number": "n2", "goes_to": goes_to, "what": ["w1"], "person": "p2" }]);
    for sentence in [
        "Nagbayad si Tess ng 150, 250 pala.",
        "Nagbayad si Tess ng 150, ay mali, 250.",
    ] {
        assert!(!closing(sentence, &paid("old_debts_paid")).may_be_saved(), "{sentence}");
        assert!(!closing(sentence, &paid("paid_out")).may_be_saved(), "{sentence}");
    }
    let drawer = json!([{ "number": "n1", "goes_to": "drawer_now" }]);
    for sentence in ["Drawer 3,270, ay mali.", "Drawer 3,270, mali. 20 sasakyan."] {
        assert_asks(sentence, &drawer, &[("n1", Question::WasItCorrected)]);
        let checked = closing(sentence, &json!([{ "number": "n1", "goes_to": "taken_back" }]));
        assert_eq!((checked.open.len(), checked.taken_back.len()), (0, 1), "{sentence}");
    }
    let unclear = closing(
        "Drawer 3.270, ay mali.",
        &json!([{ "number": "n1", "goes_to": "taken_back" }]),
    );
    assert_eq!(unclear.taken_back, ["n1".parse().unwrap()]);
}

#[test]
fn a_word_more_in_a_form_or_in_a_number_is_asked() {
    for sentence in [
        "Nagbayad si Tess ng 150 sa yelo.",
        "Nagbayad kay Tess 150.",
        "Nagbayad din si Tess ng 150.",
        "Nagbayad si Tess ng kulang na 150.",
        "Nagbayad si Tess ng kalahati, 150.",
        "Nagbayad na raw si Tess 150.",
        "Binayaran ko na si Tess ng utang ko 150.",
        "Binayaran ko si Tess at Ben ng 150.",
        "Nagbayad ako kay Tess ng 150.",
        "Nagbayad ako ng yelo para kay Tess 150.",
        "Tess paid back 150.",
        "Tess almost paid 150.",
        "Tess paid 150 short.",
        "Tess paid 150 yesterday.",
        "Tess and Ben paid 150.",
        "Tess's brother paid 150.",
        "I paid the helper 150.",
        "I almost paid Tess 150.",
        "We paid Tess 150 less.",
        "Tess owes me about 150.",
        "Tess no longer owes 150.",
        "Tess owes 150 from before.",
        "Tess owes Ben 150.",
        "Utang ni Tess dati 150.",
        "Utang ni Tess 150 bayad na.",
        "Bayad na ang utang ni Tess 150.",
        "Wala nang utang si Tess 150.",
        "Wala pang bayad ang tubig 150.",
        "Hindi na nagbayad si Tess ng 150.",
        "Kinuha ko 150 kay Tess.",
        "Kinuha ko 150, binalik ko rin.",
        "I took 150 back.",
        "Binalik ni Tess 150.",
        "Drawer 3,270, mali yata, 3,720.",
        "Drawer 3,270, mali ang bilang, 3,720.",
        "Drawer 3,270, 3,720 pala kahapon.",
        "Drawer 3,270, I mean GCash 3,720.",
        "Drawer 3,270, hindi mali, 3,720.",
        "Drawer 3,270 tama, ay 3,720.",
        "Drawer 3,270. Mali pala yung una.",
        "Yelo 90. Teka, mali. Sabon 250.",
        "Yelo 90, sabon 250, baligtad pala.",
        "Yelo 90, cancel.",
        "Yelo 90 instead of 95.",
        "Yelo 90 not 95.",
        "Yelo 90 or 95.",
        "Yelo 90 tapos naging 95.",
        "Yelo 3 270.",
        "Order 8 500.",
        "Kahon 5 500.",
        "Dumating 8 500 yelo.",
        "Sweldo isang libo at tatlong baso.",
        "Sweldo isang libo tatlong tao.",
        "Sabon 90 2 250.",
        "90 kilo bigas.",
        "90 plato bago.",
        "2x yelo 90.",
        "Yelo 2x 90.",
        "Yelo P.90.",
        "Yelo 90 each kilo.",
        "Yelo 90, per kilo.",
        "Padala 500 pesos at 20 dollars.",
        "Nagbayad si Tess ng 150 at si Ben ng 200.",
        "Si Tess nagbayad 150.",
        "Tess: paid 150.",
        "TESS PAID 150 TO ME.",
        "Nagbayad po kami ng 150 kay Tess",
        "Kuryente 800 due tomorrow.",
        "Kuryente 800 sana.",
        "Kuryente 800, hindi pa.",
        "Ibalik kay Tess 150.",
        "Undo. Yelo 90.",
        "Drawer isn't 3,270.",
        "Drawer isn’t 3,270.",
        "Drawer isnt 3,270.",
        "I didn't buy ice 90.",
        "I didnt buy ice 90.",
        "We don't have 90.",
        "Wala akong yelo 90.",
        "Walang yelo 90.",
        "Yelo 90, wala.",
        "None. Yelo 90.",
        "Never bought ice 90.",
        "It wasnt 90 for ice.",
        "Di ako bumili ng yelo 90.",
        "Yelo 90 without receipt.",
        "Yelo 90 nope.",
        "90 motor; 50 yelo.",
        "90 motor at yelo.",
        "May 90 motor.",
        "90 motor ni Tess.",
        "[90 motor]",
        "90 motor - 50",
        "90 tray 50.",
        "20 cars 20 motor.",
        "20 cars and 300 soap.",
        "Soap 300 pcs 20.",
        "Soap 20 pcs, 300.",
        "20 pcs soap 300.",
        "20 pcs at 15 each.",
        "20 cars yesterday. 300 each.",
        "12 dosena 300. 90 helper.",
        "2 helper 300.",
        "2 na helper 300.",
        "₱20 sasakyan. 30 motor.",
        "20 motor ₱500.",
        "20 motor = 500.",
        "20 motor + 5 cars.",
        "20-motor.",
        "20 motor-90.",
        "50 balde tubig.",
        "Tess Reyes owes 150.",
        "Utang ni Tess Reyes 150.",
        "Utang ni Dodong. Tess 150.",
        "Yelo ain't 90.",
        "No ice 90.",
    ] {
        let numbers = cut(sentence).numbers().count();
        for goes_to in BLANKS.into_iter().chain(["taken_back"]) {
            for others in ["paid_out", "taken_back"] {
                let lines: Vec<Value> = (1..=numbers)
                    .map(|number| {
                        let mut line = one_line(if number == 1 { goes_to } else { others })[0].clone();
                        line["number"] = json!(format!("n{number}"));
                        line
                    })
                    .collect();
                assert!(!closing(sentence, &json!(lines)).may_be_saved(), "{sentence} {goes_to}");
            }
        }
    }
}

/// Each row is a sentence about one number, the blank, and the persons and words that the answer can name there.
#[test]
fn a_person_that_the_sentence_names_is_the_person_of_the_answer() {
    let lists = Lists {
        people: ["Dodong", "Tess", "Nene"].map(String::from).to_vec(),
        ..lists()
    };
    let answers: [(Option<&str>, &[&str]); 9] = [
        (None, &[]),
        (Some("p1"), &[]),
        (Some("p2"), &[]),
        (Some("p3"), &[]),
        (None, &["w1"]),
        (None, &["w3"]),
        (None, &["w3", "w4"]),
        (None, &["w4"]),
        (Some("p2"), &["w3"]),
    ];
    for (sentence, goes_to, right) in [
        ("Utang ni Tess 150.", "not_paid", &[2, 5][..]),
        ("Utang ni Dodong 150.", "not_paid", &[1, 5]),
        ("Utang ni Aling Nene 150.", "not_paid", &[3, 6]),
        ("Utang ni Aling Baby 150.", "not_paid", &[6]),
        ("Utang ni Baby 150.", "not_paid", &[5]),
        ("Binayaran ko si Baby ng 150.", "paid_out", &[7]),
        ("Nagbayad si Tess ng 150.", "old_debts_paid", &[2, 5]),
        ("Tess paid 150.", "old_debts_paid", &[2, 4]),
        // Without a form the clause names a person of the list.
        ("Sweldo ni Tess 150.", "paid_out", &[2, 5]),
        ("Sweldo, Tess, 150.", "paid_out", &[2]),
        ("Sweldo 150. Kay Tess.", "paid_out", &[2, 5]),
        ("Sweldo ni Tess, 150, 250 pala.", "paid_out", &[]),
        // One line has one person.
        ("Sweldo ni Tess at Dodong 150.", "paid_out", &[]),
    ] {
        for (position, (person, person_words)) in answers.iter().enumerate() {
            let line = json!([{
                "number": "n1", "goes_to": goes_to, "what": ["w1"], "person": person, "person_words": person_words,
            }]);
            let Ok(checked) = check_whole(&cut(sentence), &lists, &answer("day.close", &line)) else {
                continue;
            };
            assert_eq!(
                checked.may_be_saved(),
                right.contains(&position),
                "{sentence} {person:?} {person_words:?}"
            );
        }
    }
    // A wallet has no person.
    let wallet = json!([{ "number": "n1", "goes_to": "wallet_in", "place": "m3" }]);
    assert_fits("Nagbayad si Tess ng 150 sa GCash.", &wallet);
}

#[test]
fn a_listed_place_wins_over_a_word_in_it() {
    for (places, sentence, right) in [
        (&["drawer", "petty_cash"][..], "Petty cash 800.", Some("m2")),
        (&["drawer", "petty_cash"], "Kuryente 800 cash.", Some("m1")),
        (
            &["drawer", "petty_cash"],
            "Kuryente 800 galing sa petty cash.",
            Some("m2"),
        ),
        (&["drawer", "bpi"], "BPI bank 800.", Some("m2")),
        (&["drawer", "bpi"], "Kuryente 800 sa bank BPI.", Some("m2")),
        (&["drawer", "bpi"], "Bank 800.", None),
        (&["drawer", "gcash", "gcash_ni_Tess"], "GCash 800.", Some("m2")),
        (&["drawer", "gcash", "gcash_ni_Tess"], "GCash ni Tess 800.", Some("m3")),
        (&["drawer", "gcash_ni_Dodong", "gcash_ni_Tess"], "GCash 800.", None),
        (&["drawer", "gcash_ni_Tess"], "GCash 800.", Some("m2")),
        (&["drawer", "bpi_bank", "bdo_bank"], "Bank 800.", None),
        (
            &["drawer", "bpi_bank", "bdo_bank"],
            "Kuryente 800 sa BDO bank.",
            Some("m3"),
        ),
        (&["drawer", "bpi_bank", "bdo_bank", "bank"], "Bank 800.", Some("m4")),
        (&["drawer", "bangko"], "Bank 800.", Some("m2")),
        (&["drawer", "gcash"], "Yelo 800 galing sa kaha.", Some("m1")),
        (&["drawer", "gcash"], "Yelo 800 sa kaha.", Some("m1")),
        (&["drawer", "gcash"], "Yelo 800, drawer.", Some("m1")),
        (&["drawer", "gcash"], "Kaha GCash 800.", None),
    ] {
        let lists = Lists {
            places: places.iter().map(ToString::to_string).collect(),
            ..lists()
        };
        for place in (1..=places.len()).map(|place| format!("m{place}")) {
            let line = json!([{ "number": "n1", "goes_to": "paid_out", "what": ["w1"], "place": place }]);
            let checked = check_whole(&cut(sentence), &lists, &answer("day.close", &line)).expect("a check");
            assert_eq!(
                checked.may_be_saved(),
                right == Some(place.as_str()),
                "{sentence} {place}"
            );
            if !checked.may_be_saved() {
                assert_eq!(
                    whys(&checked),
                    [("n1".to_string(), Question::WhichPlace)],
                    "{sentence} {place}"
                );
            }
        }
    }
}

#[test]
fn a_place_that_the_sentence_names_is_asked_when_the_answer_has_another() {
    for (sentence, goes_to, right) in [
        ("Kuryente 800 by GCash.", "paid_out", Some("m3")),
        ("Kuryente 800, gcash.", "paid_out", Some("m3")),
        ("Kuryente 800 galing sa bangko.", "paid_out", Some("m4")),
        ("Kuryente 800 from the bank.", "paid_out", Some("m4")),
        ("Kuryente 800, box at home.", "paid_out", Some("m2")),
        ("Kinuha ko 800 sa GCash.", "paid_out", Some("m3")),
        ("Gcash. Kuryente 800.", "paid_out", Some("m3")),
        ("Kuryente 800. Sa G-Cash.", "paid_out", Some("m3")),
        ("GCash, kuryente 800.", "paid_out", Some("m3")),
        ("Kuryente 800 by card.", "paid_out", None),
        ("Kuryente 800, Maya.", "paid_out", None),
        ("Nagbayad si Tess ng 800 sa GCash.", "old_debts_paid", Some("m3")),
        ("Tess paid 800 via bank.", "old_debts_paid", Some("m4")),
        ("GCash 800.", "wallet_in", Some("m3")),
        ("Bangko 800.", "wallet_in", Some("m4")),
        ("GCash 800.", "drawer_now", None),
    ] {
        for place in [None, Some("m1"), Some("m2"), Some("m3"), Some("m4")] {
            let line = json!([{ "number": "n1", "goes_to": goes_to, "what": ["w1"], "person": "p2", "place": place }]);
            if place.is_some() && place == right {
                assert_fits(sentence, &line);
            } else {
                assert_asks(sentence, &line, &[("n1", Question::WhichPlace)]);
            }
        }
    }
    let cost = |place: &str| {
        let line = json!([{ "number": "n1", "goes_to": "cost_total", "what": ["w1"], "place": place }]);
        check_whole(&cut("Yelo 90, GCash."), &lists(), &answer("cost.save", &line)).expect("a check")
    };
    assert!(cost("m3").may_be_saved());
    assert_eq!(whys(&cost("m1")), [("n1".to_string(), Question::WhichPlace)]);
    // Without a name the money is in the drawer, and the answer can say another place.
    let no_place = json!([{ "number": "n1", "goes_to": "paid_out", "what": ["w1"] }]);
    for sentence in [
        "Kuryente 800.",
        "Kuryente 800 cash.",
        "Kuryente 800 galing sa drawer.",
        "Kuryente 800. GCash 500.",
    ] {
        assert!(
            !whys(&closing(sentence, &no_place)).contains(&("n1".into(), Question::WhichPlace)),
            "{sentence}"
        );
    }
    // The place of an amount that is taken back is the place of the new one.
    let corrected = |place: &str| {
        json!([
            { "number": "n1", "goes_to": "taken_back" },
            { "number": "n2", "goes_to": "wallet_in", "place": place },
        ])
    };
    assert_fits("GCash 780, 870 pala.", &corrected("m3"));
    assert_asks(
        "GCash 780, 870 pala.",
        &corrected("m4"),
        &[("n2", Question::WhichPlace)],
    );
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
    assert_asks("Tess owes 260. TESS paid me 150.", &both, &asks);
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
