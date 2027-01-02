//! What each kind of blank takes, and what it refuses.

use app::actions::kinds::{Blank, Blanks, Filled, Kind};
use serde_json::{Value, json};

const ID: &str = "0194f0a0-0000-7000-8000-000000000001";

/// Checks a table of what was sent and how it is written down. `None` is a refusal, and "" an empty blank.
fn assert_kind(kind: Kind, table: &[(Value, Option<&str>)]) {
    for (sent, expected) in table {
        let written = kind.check(sent).ok().map(|filled| match filled {
            None => String::new(),
            Some(filled) => match serde_json::to_value(&filled).expect("a value") {
                Value::String(text) => text,
                other => other.to_string(),
            },
        });
        assert_eq!(written.as_deref(), *expected, "{kind:?} {sent}");
    }
}

#[test]
fn money() {
    assert_kind(
        Kind::Money,
        &[
            (json!("1500"), Some("1500")),
            (json!("1,500"), Some("1500")),
            (json!(" 1,500.00 "), Some("1500")),
            (json!("1,234,567.89"), Some("1234567.89")),
            (json!("90.5"), Some("90.5")),
            (json!("0"), Some("0")),
            (json!("0.00000001"), Some("0.00000001")),
            (json!("999999999999.99999999"), Some("999999999999.99999999")),
            (json!(""), Some("")),
            (Value::Null, Some("")),
            (json!("1,50"), None),
            (json!("1,5000"), None),
            (json!("1500,000"), None),
            (json!("0,500"), None),
            (json!(",500"), None),
            (json!("1.500,00"), None),
            (json!("90."), None),
            (json!(".5"), None),
            (json!("0.000000001"), None),
            (json!("1000000000000"), None),
            (json!("-90"), None),
            (json!("+90"), None),
            (json!("9e1"), None),
            (json!("ice"), None),
            (json!(90), None),
        ],
    );
    let same = |text: &str| Kind::Money.check(&json!(text)).expect("money");
    assert_eq!(same("1,500"), same("1500"));
}

#[test]
fn number() {
    assert_kind(
        Kind::Number,
        &[
            (json!("0"), Some("0")),
            (json!("12"), Some("12")),
            (json!("1,200"), Some("1200")),
            (json!(""), Some("")),
            (json!("1.5"), None),
            (json!("-1"), None),
            (json!("99999999999999999999"), None),
            (json!(12), None),
        ],
    );
}

#[test]
fn day() {
    assert_kind(
        Kind::Day,
        &[
            (json!("2027-01-18"), Some("2027-01-18")),
            (json!(""), Some("")),
            (json!("2027-02-29"), None),
            (json!("18-01-2027"), None),
            (json!("2027-1-18"), None),
            (json!("2027-01-18T10:00"), None),
            (json!("today"), None),
        ],
    );
}

#[test]
fn words() {
    assert_kind(
        Kind::Words { longest: 5 },
        &[
            (json!(" Ice "), Some("Ice")),
            (json!("a\n b"), Some("a b")),
            (json!("yeló!"), Some("yeló!")),
            (json!("  "), Some("")),
            (json!("Market"), None),
            // Signs that nobody sees do not count.
            (json!("\u{200B}Ice \u{200E}\u{FEFF}"), Some("Ice")),
            (json!("Y\u{202A}el\u{202E}\u{2060}o\u{2066}s\u{2069}"), Some("Yelos")),
            (json!(" \u{200B}\u{200C} \u{200D}\u{200F}\u{2060}\u{FEFF}"), Some("")),
            (
                json!("Y\u{AD}e\u{61C}l\u{180E}o\u{2062}s\u{206A}\u{FFF9}\u{1D173}\u{E0020}"),
                Some("Yelos"),
            ),
            (
                json!("Y\u{34F}e\u{115F}\u{1160}l\u{3164}o\u{FFA0}s\u{FE0F}\u{E0100}"),
                Some("Yelos"),
            ),
            (json!("\u{3164}\u{FE00}"), Some("")),
            // A letter and its accent are one letter.
            (json!("Yelo\u{301}s"), Some("Yel\u{F3}s")),
            (json!("a\u{0}b"), None),
            (json!(["Ice"]), None),
        ],
    );
}

#[test]
fn shop_person_and_place() {
    for kind in [Kind::Shop, Kind::Person, Kind::Place] {
        assert_kind(
            kind,
            &[
                (json!(ID), Some(ID)),
                (json!(""), Some("")),
                (json!("drawer"), None),
                (json!(1), None),
            ],
        );
    }
}

#[test]
fn record() {
    assert_kind(
        Kind::Record,
        &[
            (json!(ID), Some(ID)),
            (json!(ID.to_uppercase()), Some(ID)),
            (json!(""), Some("")),
            (Value::Null, Some("")),
            (json!("ice-key-1"), None),
            (json!(1), None),
        ],
    );
}

#[test]
fn choice() {
    assert_kind(
        Kind::Choice(&["blue", "green"]),
        &[
            (json!("blue"), Some("blue")),
            (json!(""), Some("")),
            (json!("Blue"), None),
            (json!("red"), None),
        ],
    );
}

#[test]
fn who() {
    assert_kind(
        Kind::Who,
        &[
            (json!(ID), Some(ID)),
            (json!(" Tess "), Some("Tess")),
            (json!("x".repeat(120)), Some("x".repeat(120).as_str())),
            (json!(""), Some("")),
            (json!("x".repeat(121)), None),
            (json!(7), None),
        ],
    );
}

#[test]
fn lines() {
    const PAID: Kind = Kind::Lines(&[
        Blank {
            name: "what",
            kind: Kind::Words { longest: 120 },
            is_needed: true,
        },
        Blank {
            name: "amount",
            kind: Kind::Money,
            is_needed: false,
        },
    ]);
    assert_kind(
        PAID,
        &[
            (
                json!([{ "what": "Ice", "amount": "90.00" }, { "what": "", "amount": null }, {}, { "what": "Rice" }]),
                Some(r#"[{"amount":"90","what":"Ice"},{"what":"Rice"}]"#),
            ),
            (json!([{ "what": " " }]), Some("")),
            (json!([]), Some("")),
            (Value::Null, Some("")),
            (json!([{ "amount": "90" }]), None),
            (json!([{ "what": "Ice", "from": "" }]), None),
            (json!(["Ice"]), None),
            (json!({ "what": "Ice" }), None),
            (json!("Ice"), None),
            (json!(vec![json!({}); 200]), Some("")),
            (json!(vec![json!({}); 201]), None),
        ],
    );
    let two_wrong = json!([{ "what": "Ice", "amount": "1,50" }, {}, { "amount": "90" }]);
    assert_eq!(
        PAID.check(&two_wrong),
        Err("Line 1, amount: Write an amount, such as 1,500 or 90.50. Line 3, what: Fill this in.".into())
    );
    static EVENING: [Blank; 1] = [Blank {
        name: "paid_out",
        kind: PAID,
        is_needed: false,
    }];
    let named = |lines: Value| {
        let needs =
            Blanks::fill(&EVENING, json!({ "paid_out": lines }).as_object().unwrap()).expect_err("a wrong line");
        let places = needs[0].lines.iter().map(|need| (need.line, need.blank));
        places.collect::<Vec<_>>()
    };
    assert_eq!(named(two_wrong), [(1, "amount"), (3, "what")]);
    // The sentence says more than the lines could.
    assert_eq!(named(json!([{ "amount": "90" }, { "from": "box" }])), []);
    assert_eq!(named(json!("Ice")), []);
}

#[test]
fn yes_no() {
    assert_kind(
        Kind::YesNo,
        &[
            (json!(true), Some("true")),
            (json!(false), Some("false")),
            (Value::Null, Some("")),
            (json!("yes"), None),
            (json!(1), None),
        ],
    );
}

#[test]
fn every_missing_or_wrong_blank_is_named_at_once() {
    static BLANKS: [Blank; 3] = [
        Blank {
            name: "what",
            kind: Kind::Words { longest: 120 },
            is_needed: true,
        },
        Blank {
            name: "amount",
            kind: Kind::Money,
            is_needed: true,
        },
        Blank {
            name: "who",
            kind: Kind::Person,
            is_needed: false,
        },
    ];
    let raw = json!({ "amount": "1,50" });
    let needs = Blanks::fill(&BLANKS, raw.as_object().unwrap()).expect_err("two blanks are not right");
    assert_eq!(
        needs.iter().map(|need| need.name).collect::<Vec<_>>(),
        ["what", "amount"]
    );

    let raw = json!({ "what": "Ice", "amount": "90.00", "who": "" });
    let blanks = Blanks::fill(&BLANKS, raw.as_object().unwrap()).expect("all blanks are right");
    assert_eq!(
        serde_json::to_value(&blanks).unwrap(),
        json!({ "what": "Ice", "amount": "90" })
    );
    assert_eq!(
        blanks.words("what").map(Filled::Words),
        Some(Filled::Words("Ice".into()))
    );
    assert_eq!(blanks.id("who"), None);
}
