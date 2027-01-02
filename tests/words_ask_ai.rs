//! What the AI gets about a sentence, and what its answer puts on the card.

#[path = "support/shop.rs"]
mod shop;
#[path = "support/words_ai.rs"]
mod words_ai;

use app::words::ask_ai::{ask, fingerprint, is_on, request};
use app::words::card::{Card, Goes, Takes, Who, money_as_typed};
use app::words::names::{Names, Place, PlaceSort};
use app::words::numbers::cut;
use app::words::passed::{Passed, of_now};
use app::words::slip::{Answer, GoesTo, Question, check};
use laravel::foundation::Application;
use laravel::http::client::{self, Request};
use laravel::numeric::Decimal;
use serde_json::{Value, json};
use shop::Business;
use words_ai::{MODEL, URL, add_model, calls, model_that_says, reply, right_model, sent, sentence, words_on};

fn names() -> Names<u32> {
    let places = [
        (101, "Drawer", PlaceSort::Drawer),
        (102, "Box at home", PlaceSort::Box),
        (103, "GCash of Jen", PlaceSort::Wallet),
        (104, "GCash of Tess", PlaceSort::Wallet),
        (105, "Maya", PlaceSort::Wallet),
    ];
    let people = [(1, "Dodong"), (2, "Tess"), (3, "Ben"), (4, "Ben")];
    Names {
        people: people.map(|(id, name)| (id, name.to_owned())).into(),
        places: places
            .map(|(id, name, sort)| Place {
                id,
                name: name.to_owned(),
                sort,
            })
            .into(),
        costs: Vec::new(),
    }
}

/// The card for this answer. Every number of the sentence is on it once.
fn card(sentence: &str, answer: &Value) -> Card<u32> {
    let (names, found) = (names(), names().find(sentence));
    let cut = cut(sentence, &found.lists()).expect("a short text");
    let answer: Answer = serde_json::from_value(answer.clone()).expect("the strict shape");
    let checked = check(&cut, &found.lists(), &answer).expect("an answer about this sentence");
    let card = Card::of(&cut, &names, &found, &checked);
    let on_it = card.filled.len() + card.open.len() + card.not_money.len() + card.taken_back.len() + card.weak.len();
    assert_eq!(on_it, cut.numbers().count(), "{sentence}");
    assert!(!card.may_be_saved() || card.open.is_empty());
    card
}

fn line(goes_to: &str, more: Value) -> Value {
    let mut line = json!({ "number": "n1", "goes_to": goes_to });
    line.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    json!({ "action": if goes_to == "cost_total" { "cost.save" } else { "day.close" }, "lines": [line] })
}

#[test]
fn a_line_goes_on_the_card_or_waits() {
    let filled = |goes: Goes<u32>| (Some(goes), None);
    let waits = |why: Question| (None, Some(why));
    let table = [
        ("Drawer 300", line("drawer_now", json!({})), filled(Goes::DrawerNow)),
        (
            "Ice 300",
            line("paid_out", json!({ "what": ["w1"] })),
            filled(Goes::PaidOut {
                what: "Ice".into(),
                person: None,
                from: None,
            }),
        ),
        // The drawer needs no place, and another place has its ID.
        (
            "Ice 300 kaha",
            line("paid_out", json!({ "what": ["w1"], "place": "m1" })),
            filled(Goes::PaidOut {
                what: "Ice".into(),
                person: None,
                from: None,
            }),
        ),
        (
            "Ice 300 sa bahay, Dodong",
            line("paid_out", json!({ "what": ["w1"], "place": "m1", "person": "p1" })),
            filled(Goes::PaidOut {
                what: "Ice".into(),
                person: Some(Who::Known(1)),
                from: Some(102),
            }),
        ),
        (
            "Maya 300",
            line("wallet_in", json!({ "place": "m1" })),
            filled(Goes::WalletIn { place: 105 }),
        ),
        // Two wallets have this name.
        (
            "GCash 300",
            line("wallet_in", json!({ "place": "m1" })),
            waits(Question::WhichPlace),
        ),
        (
            "Dodong owes 300",
            line("not_paid", json!({ "person": "p1" })),
            filled(Goes::NotPaid { person: Who::Known(1) }),
        ),
        (
            "Baby owes 300",
            line("not_paid", json!({ "person_words": ["w1"] })),
            filled(Goes::NotPaid {
                person: Who::New("Baby".into()),
            }),
        ),
        // The answer calls a person of the business new.
        (
            "Dodong owes 300",
            line("not_paid", json!({ "person_words": ["w1"] })),
            filled(Goes::NotPaid { person: Who::Known(1) }),
        ),
        // Two people have this name.
        (
            "Ben owes 300",
            line("not_paid", json!({ "person": "p1" })),
            waits(Question::Who),
        ),
        (
            "Ben owes 300",
            line("not_paid", json!({ "person_words": ["w1"] })),
            waits(Question::Who),
        ),
        (
            "Tess paid 300",
            line("old_debts_paid", json!({ "person": "p1" })),
            filled(Goes::OldDebtPaid {
                person: Who::Known(2),
                place: None,
            }),
        ),
        ("I took 300", line("i_took", json!({})), filled(Goes::ITook)),
        (
            "Ice 300 cash",
            line("cost_total", json!({ "what": ["w1"], "place": "m1" })),
            filled(Goes::CostTotal {
                what: "Ice".into(),
                person: None,
                from: 101,
            }),
        ),
        // A cost names only people whom the business has.
        (
            "Ice 300 cash, Baby",
            line(
                "cost_total",
                json!({ "what": ["w1"], "place": "m1", "person_words": ["w3"] }),
            ),
            waits(Question::Who),
        ),
        // No card keeps a whole sentence.
        (
            "ice and water and soap and rice 300",
            line("paid_out", json!({ "what": ["w1", "w2", "w3", "w4", "w5", "w6"] })),
            waits(Question::What),
        ),
    ];
    for (sentence, answer, (goes, why)) in table {
        let card = card(sentence, &answer);
        assert_eq!(card.filled.first().map(|(_, goes)| goes.clone()), goes, "{sentence}");
        assert_eq!(card.open.first().map(|open| open.why), why, "{sentence}");
        for open in &card.open {
            assert_eq!(
                (open.number.as_str(), &open.amounts),
                ("300", &vec!["300".to_owned()]),
                "{sentence}"
            );
        }
    }
}

/// The table "A name that no line has" of section 13.
#[test]
fn a_name_that_no_line_has_opens_its_number() {
    let paid = |number: &str, word: &str, place: Value| json!({ "number": number, "goes_to": "paid_out", "what": [word], "place": place });
    let day = |lines: Value| json!({ "action": "day.close", "lines": lines });
    let drawer = |number: &str| json!({ "number": number, "goes_to": "drawer_now" });
    let none = || Value::Null;
    // The number that waits, where it goes, and the people and the places that the person picks from.
    type Waits<'a> = (&'a str, Value, &'a [u32], &'a [u32]);
    let table: Vec<(&str, Value, Vec<Waits>)> = vec![
        // The answer has the name.
        ("Ice 90 from Maya", day(json!([paid("n1", "w1", json!("m1"))])), vec![]),
        ("Ice, 90, Maya", day(json!([paid("n1", "w1", json!("m1"))])), vec![]),
        ("Ice 90 cash", day(json!([paid("n1", "w1", none())])), vec![]),
        // Two wallets have it: the line keeps its words.
        (
            "Ice 90 from GCash",
            day(json!([paid("n1", "w1", json!("m1"))])),
            vec![("90", json!("paid_out"), &[], &[103, 104])],
        ),
        // The answer leaves it out, for each kind of line.
        (
            "Ice 90 from Maya",
            day(json!([paid("n1", "w1", none())])),
            vec![("90", json!("paid_out"), &[], &[105])],
        ),
        (
            "Ice, 90, Maya",
            day(json!([paid("n1", "w1", none())])),
            vec![("90", json!("paid_out"), &[], &[105])],
        ),
        (
            "Tess paid 150 by Maya",
            day(json!([{ "number": "n1", "goes_to": "old_debts_paid", "person": "p1" }])),
            vec![("150", json!("old_debts_paid"), &[2], &[105])],
        ),
        (
            "Tess paid her old 150 by Maya",
            day(json!([{ "number": "n1", "goes_to": "old_debts_paid", "person": "p1" }])),
            vec![("150", none(), &[2], &[105])],
        ),
        (
            "I took 300 from Maya",
            day(json!([{ "number": "n1", "goes_to": "i_took" }])),
            vec![("300", none(), &[], &[105])],
        ),
        (
            "Kinuha ko 300 sa Maya",
            day(json!([{ "number": "n1", "goes_to": "i_took" }])),
            vec![("300", json!("i_took"), &[], &[105])],
        ),
        // The check asks already, and the name goes with the number.
        (
            "Kinuha ko 300 sa Maya",
            day(json!([{ "number": "n1", "goes_to": "i_took", "place": "m1" }])),
            vec![("300", json!("i_took"), &[], &[105])],
        ),
        (
            "Got 300 in Maya",
            day(json!([{ "number": "n1", "goes_to": "money_in_no_sale" }])),
            vec![("300", none(), &[], &[105])],
        ),
        (
            "Ice 90 from Maya",
            json!({ "action": "cost.save", "lines": [{ "number": "n1", "goes_to": "cost_total", "what": ["w1"] }] }),
            vec![("90", json!("cost_total"), &[], &[105])],
        ),
        (
            "Ice 90 from Maya and cash",
            json!({ "action": "cost.save", "lines": [{ "number": "n1", "goes_to": "cost_total", "what": ["w1"], "place": "m2" }] }),
            vec![("90", json!("cost_total"), &[], &[101, 105])],
        ),
        // Every time that a name is said needs a line, and the one beside it can not hide the other.
        (
            "Maya 780. Ice 90 from Maya",
            day(json!([{ "number": "n1", "goes_to": "wallet_in", "place": "m1" }, paid("n2", "w2", none())])),
            vec![("90", json!("paid_out"), &[], &[105])],
        ),
        (
            "Ice, 90, Maya, soap, 250, Maya",
            day(json!([paid("n1", "w1", none()), paid("n2", "w3", json!("m1"))])),
            vec![("90", json!("paid_out"), &[], &[105])],
        ),
        // A person too.
        (
            "Helper Dodong 500",
            day(json!([paid("n1", "w1", none())])),
            vec![("500", json!("paid_out"), &[1], &[])],
        ),
        (
            "Maya 780 from Tess",
            day(json!([{ "number": "n1", "goes_to": "wallet_in", "place": "m1" }])),
            vec![("780", json!("wallet_in"), &[2], &[105])],
        ),
        (
            "Ben owes 20",
            day(json!([{ "number": "n1", "goes_to": "not_paid", "person": "p1" }])),
            vec![("20", json!("not_paid"), &[3, 4], &[])],
        ),
        // What waits gets the name, and the line beside it stays.
        (
            "Drawer 500. Ice 90 and soap 250 from Maya",
            day(json!([drawer("n1")])),
            vec![("90", none(), &[], &[105]), ("250", none(), &[], &[105])],
        ),
        // The number before is taken back, and a box that is counted is no place.
        (
            "Maya 500, mali, 600 pala",
            day(
                json!([{ "number": "n1", "goes_to": "taken_back" }, { "number": "n2", "goes_to": "wallet_in", "place": "m1" }]),
            ),
            vec![],
        ),
        ("Bigas, 2 box, 2,400", day(json!([paid("n2", "w1", none())])), vec![]),
        // A sign between the name and the number hides neither.
        (
            "Ice 90-Maya",
            day(json!([paid("n1", "w1", none())])),
            vec![("90", none(), &[], &[105])],
        ),
        (
            "Maya-780, ice 90",
            day(json!([paid("n2", "w2", none())])),
            vec![("780", none(), &[], &[105])],
        ),
        (
            "Ice 90/Maya",
            day(json!([paid("n1", "w1", none())])),
            vec![("90", none(), &[], &[105])],
        ),
        ("(Maya) 780", day(json!([])), vec![("780", none(), &[], &[105])]),
        ("Tess:150", day(json!([])), vec![("150", none(), &[2], &[])]),
        // Without a number in its clause and its sentence it belongs to the one before.
        (
            "Ice 90. From Maya.",
            day(json!([paid("n1", "w1", none())])),
            vec![("90", json!("paid_out"), &[], &[105])],
        ),
    ];
    let mut wrong = Vec::new();
    for (sentence, answer, waits) in table {
        let card = card(sentence, &answer);
        let open: Vec<Value> = card
            .open
            .iter()
            .map(|open| json!([open.number, open.known.goes_to, open.known.people, open.known.places]))
            .collect();
        let expected: Vec<Value> = waits
            .into_iter()
            .map(|(number, goes_to, people, places)| json!([number, goes_to, people, places]))
            .collect();
        if open != expected {
            wrong.push(format!("{sentence}: {open:?}, and not {expected:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn the_same_number_twice_has_two_names() {
    let card = card("Yelo 90, ice 90", &json!({ "action": "day.close", "lines": [] }));
    let names: Vec<&str> = card.open.iter().map(|open| open.name.as_str()).collect();
    assert_eq!(names, ["n1", "n2"]);
}

#[test]
fn a_new_person_is_named_on_the_card() {
    let answer = line("not_paid", json!({ "person_words": ["w1"] }));
    assert_eq!(card("Baby owes 300", &answer).new_people(), ["Baby"]);
    let answer = line("not_paid", json!({ "person": "p1" }));
    assert!(card("Dodong owes 300", &answer).new_people().is_empty());
}

#[test]
fn an_open_number_offers_what_our_code_read() {
    let card = card(
        "Drawer 500. Washers 3 x 400",
        &json!({ "action": "day.close", "lines": [] }),
    );
    let open: Vec<Value> = card.open.iter().map(|open| json!(open)).collect();
    assert_eq!(
        open[0],
        json!({
            "name": "n1", "number": "500", "why": "left_out", "amounts": ["500"], "times": null,
            "known": { "goes_to": null, "what": null, "people": [], "places": [101] },
        })
    );
    let times = open.iter().find(|open| !open["times"].is_null()).expect("a product");
    assert_eq!(times["amounts"], json!(["1,200", "400"]));
    assert_eq!(times["times"], json!({ "count": 3, "each": "400", "total": "1,200" }));
}

#[test]
fn an_amount_stands_on_the_card_as_a_person_types_it() {
    for (amount, typed) in [
        ("90", "90"),
        ("3270", "3,270"),
        ("3270.50", "3,270.5"),
        ("1234567", "1,234,567"),
        ("100", "100"),
        ("0", "0"),
    ] {
        assert_eq!(money_as_typed(&amount.parse::<Decimal>().unwrap()), typed);
    }
}

#[test]
fn another_model_or_a_changed_text_is_off() {
    let passed = Passed {
        kind: "openai".into(),
        model_id: MODEL.into(),
        fingerprint: fingerprint(),
        runs: 220,
        wrong: 0,
    };
    let change = |change: fn(&mut Passed)| {
        let mut line = passed.clone();
        change(&mut line);
        of_now(&[line]).len()
    };
    assert_eq!(
        of_now(std::slice::from_ref(&passed)),
        [(app::models::AiProviderKind::OpenAi, MODEL.into())]
    );
    assert_eq!(change(|line| line.fingerprint = "another text".into()), 0);
    assert_eq!(change(|line| line.runs = 219), 0);
    assert_eq!(change(|line| line.wrong = 1), 0);
    assert_eq!(change(|line| line.kind = "nobody".into()), 0);
    // The business chooses the address, so the same name can be another model.
    for kind in ["openai_compatible", "systemone_compatible", "classifier"] {
        assert!(app::models::AiProviderKind::parse(kind).is_some(), "{kind}");
        let line = Passed {
            kind: kind.into(),
            ..passed.clone()
        };
        assert_eq!(of_now(&[line]), [], "{kind}");
    }
    // The fingerprint is about our text and says nothing about the sentence.
    let found = names().find("Ice 90");
    let first = request(&cut("Ice 90", &found.lists()).unwrap(), &found);
    assert!(!first.system.contains("Ice"));
}

#[laravel::test(app = words_on)]
async fn only_a_model_that_passed_is_asked(app: Application) -> laravel::Result<()> {
    let jen = Business::without_vat(&app, "words-other-model").await?;
    let http = right_model();
    assert!(!is_on(jen.id).await?);
    add_model(jen.id, "another-model").await?;
    assert!(!is_on(jen.id).await?);
    let found = names().find(sentence(6));
    let cut = cut(sentence(6), &found.lists()).unwrap();
    assert_eq!(ask(jen.id, jen.owner.id as i64, &cut, &found).await, None);
    http.assert_nothing_sent();
    assert_eq!(calls(jen.id).await?, 0);
    Ok(())
}

/// The file with the models that passed is empty, so a server without the test setting asks nobody.
#[laravel::test]
async fn without_a_passed_model_the_words_are_off(app: Application) -> laravel::Result<()> {
    let jen = Business::without_vat(&app, "words-off").await?;
    add_model(jen.id, MODEL).await?;
    let http = right_model();
    assert!(!is_on(jen.id).await?);
    let found = names().find(sentence(6));
    let cut = cut(sentence(6), &found.lists()).unwrap();
    assert_eq!(ask(jen.id, jen.owner.id as i64, &cut, &found).await, None);
    http.assert_nothing_sent();
    Ok(())
}

#[laravel::test(app = words_on)]
async fn wrong_shape_is_repaired_once_then_empty(app: Application) -> laravel::Result<()> {
    let jen = Business::without_vat(&app, "words-shape").await?;
    add_model(jen.id, MODEL).await?;
    assert!(is_on(jen.id).await?);
    let said = "Maya 200. Drawer 3,000.";
    let found = names().find(said);
    let cut = cut(said, &found.lists()).unwrap();
    let right = json!({ "action": "day.close", "lines": [
        { "number": "n1", "goes_to": "wallet_in", "place": "m1" }, { "number": "n2", "goes_to": "drawer_now" },
    ]});
    let with_an_amount = json!({ "action": "day.close", "lines": [
        { "number": "n1", "goes_to": "wallet_in", "place": "m1", "amount": "9999" },
    ]});
    let of_another_sentence = json!({ "action": "day.close", "lines": [{ "number": "n9", "goes_to": "drawer_now" }] });
    let owner = jen.owner.id as i64;
    // What the model says the first and the second time, how often it is asked, and whether the words are read.
    let table = [
        (with_an_amount.to_string(), right.to_string(), 2, true),
        (with_an_amount.to_string(), with_an_amount.to_string(), 2, false),
        ("Sure! Drawer 3,000".into(), "Sorry".into(), 2, false),
        // The shape is right, and the number is not in the sentence.
        (of_another_sentence.to_string(), right.to_string(), 1, false),
        (right.to_string(), String::new(), 1, true),
    ];
    let mut so_far = 0;
    for (first, second, tries, is_read) in table {
        let http = client::fake()
            .with(URL, client::sequence().push(reply(&first)).push(reply(&second)))
            .prevent_stray_requests();
        let checked = ask(jen.id, owner, &cut, &found).await;
        assert_eq!(checked.is_some(), is_read, "{first}");
        assert_eq!(
            checked.is_some_and(|checked| checked.may_be_saved()),
            is_read,
            "{first}"
        );
        http.assert_sent_count(tries);
        so_far += tries as i64;
        assert_eq!(calls(jen.id).await?, so_far);
    }
    // Away both times.
    let http = client::fake()
        .with(URL, client::failed_connection())
        .prevent_stray_requests();
    assert_eq!(ask(jen.id, owner, &cut, &found).await, None);
    http.assert_sent_count(2);
    // A text without a number is not sent.
    let http = model_that_says(&right);
    let found = names().find("Closed.");
    let no_number = app::words::numbers::cut("Closed.", &found.lists()).unwrap();
    assert_eq!(ask(jen.id, owner, &no_number, &found).await, None);
    http.assert_nothing_sent();
    Ok(())
}

#[laravel::test(app = words_on)]
async fn only_names_in_the_sentence_go_to_the_ai(app: Application) -> laravel::Result<()> {
    let jen = Business::without_vat(&app, "words-names").await?;
    add_model(jen.id, MODEL).await?;
    let mut all = names();
    all.people = (0..98).map(|id| (1_000 + id, format!("Customer {id}"))).collect();
    all.people.extend([(1, "Dodong".into()), (2, "Aling Tess".into())]);
    assert_eq!(all.people.len(), 100);
    let found = all.find(sentence(1));
    let cut = cut(sentence(1), &found.lists()).unwrap();
    let http = client::fake().with(URL, reply("{}")).prevent_stray_requests();
    ask(jen.id, jen.owner.id as i64, &cut, &found).await;
    http.assert_sent(|request: &Request| {
        let text = request.data().to_string();
        let sent = sent(request);
        // The names stand as the sentence says them.
        assert_eq!(sent["people"], json!([{ "p1": "Dodong" }, { "p2": "Tess" }]));
        assert_eq!(sent["pieces"][0], json!({ "w1": "Closed" }));
        assert_eq!(sent["pieces"][3], json!({ "n1": "3,270" }));
        assert!(!text.contains("Customer") && !text.contains("Aling") && !text.contains("words-names"));
        let mut keys: Vec<&String> = sent.as_object().unwrap().keys().collect();
        keys.sort();
        assert_eq!(keys, ["costs", "people", "pieces", "places"]);
        true
    });
    Ok(())
}

/// What a line of each kind can have, as the page checks it too.
const TAKES: &str = include_str!("fixtures/lines_of_words.json");

const OF_THE_DAY: [&str; 9] = [
    "drawer_now",
    "paid_out",
    "wallet_in",
    "not_paid",
    "old_debts_paid",
    "i_took",
    "money_in_no_sale",
    "stays_for_tomorrow",
    "said_total",
];

/// The door says what each kind takes, and the page reads the same table.
#[test]
fn the_door_and_the_page_have_one_table_of_what_a_line_takes() {
    let takes: serde_json::Map<String, Value> = OF_THE_DAY
        .into_iter()
        .chain(["cost_total"])
        .map(|kind| {
            let goes_to: GoesTo = serde_json::from_value(json!(kind)).expect("a kind of line");
            (kind.to_owned(), json!(Takes::of(goes_to)))
        })
        .collect();
    let table: Value = serde_json::from_str(TAKES).expect("a table");
    assert_eq!(table, Value::Object(takes));
}

/// Every kind of line, with every person and place: what is on the card, ready or open, is what the kind takes.
#[test]
fn a_number_has_only_what_its_line_can_take() {
    let table: Value = serde_json::from_str(TAKES).expect("a table");
    // In "Ice 300 Ana Maya": the words of each, and what the answer says.
    let people = [
        ("", json!({})),
        ("Tess", json!({ "person": "p1" })),
        ("Ben", json!({ "person": "p1" })),
        ("Baby", json!({ "person_words": ["w2"] })),
    ];
    let places = [
        ("", json!({})),
        ("cash", json!({ "place": "m1" })),
        ("Maya", json!({ "place": "m1" })),
    ];
    let mut counts = (0, 0);
    for kind in OF_THE_DAY.into_iter().chain(["cost_total"]) {
        let is_cost = kind == "cost_total";
        // A number that waits can become every line of its card.
        let takes_of_the_card = &table[if is_cost { "cost_total" } else { "paid_out" }];
        for (person, says_person) in &people {
            for (place, says_place) in &places {
                // Without the name in the answer our code finds it, and the number waits too.
                for (says_person, says_place) in [(says_person, says_place), (&json!({}), &json!({}))] {
                    let mut more = json!({ "what": ["w1"] });
                    for says in [says_person, says_place] {
                        more.as_object_mut().unwrap().extend(says.as_object().unwrap().clone());
                    }
                    let sentence = format!("Ice 300 {person} {place}");
                    let card = card(sentence.trim(), &line(kind, more));
                    let may_be_new = takes_of_the_card["person"] == "anybody";
                    assert!(
                        may_be_new || card.new_people().is_empty(),
                        "{kind}, {sentence}: {card:?}"
                    );
                    for open in &card.open {
                        counts.0 += 1;
                        let is_new = |who: &Who<u32>| matches!(who, Who::New(_));
                        assert!(
                            may_be_new || !open.known.people.iter().any(is_new),
                            "{kind}, {sentence}"
                        );
                        assert!(open.known.what.as_deref().is_none_or(|what| what == "Ice"));
                    }
                    for (_, goes) in &card.filled {
                        counts.1 += 1;
                        let (has_person, has_place) = match goes {
                            Goes::PaidOut { person, from, .. } => (person.is_some(), from.is_some()),
                            Goes::NotPaid { .. } => (true, false),
                            Goes::OldDebtPaid { place, .. } => (true, place.is_some()),
                            Goes::WalletIn { .. } => (false, true),
                            Goes::CostTotal { person, .. } => (person.is_some(), true),
                            Goes::DrawerNow | Goes::ITook | Goes::StaysForTomorrow | Goes::SaidTotal => (false, false),
                        };
                        assert!(!has_person || table[kind]["person"] != "nobody", "{kind}, {sentence}");
                        assert!(!has_place || table[kind]["place"] == true, "{kind}, {sentence}");
                    }
                }
            }
        }
    }
    assert!(counts.0 > 100 && counts.1 > 25, "{counts:?}");
}

/// A place that is said is never silently the drawer, for a shop with BPI Savings and without Maya.
#[test]
fn a_place_that_is_not_one_of_the_shop_is_asked() {
    let mut names = names();
    names.places.truncate(3);
    names.places.push(Place {
        id: 106,
        name: "BPI Savings".into(),
        sort: PlaceSort::Bank,
    });
    let paid = |more: Value| {
        let mut line = json!({ "number": "n1", "goes_to": "paid_out", "what": ["w1"] });
        line.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        json!({ "action": "day.close", "lines": [line] })
    };
    let cost = json!({ "action": "cost.save", "lines": [{ "number": "n1", "goes_to": "cost_total", "what": ["w1"] }] });
    let all = [101, 102, 103, 106];
    for (sentence, answer, places) in [
        ("Ice 90 from BPI", paid(json!({})), &[106][..]),
        ("Ice 90 from Maya", paid(json!({})), &all),
        ("Ice 90 bank", paid(json!({})), &[106]),
        ("Ice 90 from Maya", cost, &all),
    ] {
        let found = names.find(sentence);
        let cut = cut(sentence, &found.lists()).unwrap();
        let answer: Answer = serde_json::from_value(answer).unwrap();
        let card = Card::of(&cut, &names, &found, &check(&cut, &found.lists(), &answer).unwrap());
        let [open] = card.open.as_slice() else {
            panic!("{sentence} waits: {card:?}");
        };
        assert_eq!(
            (open.why, open.known.places.as_slice()),
            (Question::WhichPlace, places),
            "{sentence}"
        );
        assert_eq!(open.known.what.as_deref(), Some("Ice"), "{sentence}");
    }
}

/// The point of "Sta." ends no sentence, so the number before it keeps its line.
#[test]
fn the_point_in_a_listed_name_ends_no_sentence() {
    let mut names = names();
    names.places[4].name = "Sta. Cruz Coop".into();
    let sentence = "Ice 90. Soap from Sta. Cruz Coop 500";
    let found = names.find(sentence);
    let cut = cut(sentence, &found.lists()).unwrap();
    let lines = json!([
        { "number": "n1", "goes_to": "paid_out", "what": ["w1"] },
        { "number": "n2", "goes_to": "paid_out", "what": ["w2"] },
    ]);
    let answer: Answer = serde_json::from_value(json!({ "action": "day.close", "lines": lines })).unwrap();
    let card = Card::of(&cut, &names, &found, &check(&cut, &found.lists(), &answer).unwrap());
    let open: Vec<(&str, &[u32])> = card
        .open
        .iter()
        .map(|one| (one.number.as_str(), one.known.places.as_slice()))
        .collect();
    assert_eq!(open, [("500", &[105][..])]);
}

/// A new name for one cost is not on a button, because the door takes only people whom the business has.
#[test]
fn a_cost_that_waits_keeps_no_new_name() {
    let line = json!({ "number": "n1", "goes_to": "cost_total", "what": ["w4"], "person_words": ["w2"] });
    let card = card(
        "Paid Baby 500 for ice",
        &json!({ "action": "cost.save", "lines": [line] }),
    );
    let [open] = card.open.as_slice() else {
        panic!("one number waits: {card:?}");
    };
    assert_eq!(open.known.goes_to, Some(GoesTo::CostTotal));
    assert_eq!(open.known.what.as_deref(), Some("ice"));
    assert_eq!((open.known.people.len(), card.new_people().len()), (0, 0));
}
