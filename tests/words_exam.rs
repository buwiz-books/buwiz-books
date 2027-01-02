//! The 44 sentences of exam/evening/sentences.json with their right answers, and with broken ones. No AI is called.

use std::collections::BTreeMap;

use app::words::numbers::{Ask, Cut, NumberName, Reading};
use app::words::slip::{Answer, Blank, Checked, GoesTo, Line, Lists, Person, Question, Refused, SlipAction};
use laravel::numeric::Decimal;
use serde::Deserialize;
use serde_json::{Value, json};

#[path = "support/words.rs"]
mod words;
use words::{check_whole, cut, cut_with, evening, number};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Exam {
    accounts: Vec<String>,
    places: Vec<String>,
    /// The people that each shop knows.
    people: BTreeMap<String, Vec<String>>,
    sentences: Vec<Sentence>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Sentence {
    no: usize,
    language: String,
    kind: String,
    shop: String,
    /// What was in the drawer in the morning.
    morning: Option<Decimal>,
    sentence: String,
    answer: Answer,
    /// What our code fills from the right answer.
    blanks: Vec<Value>,
    asks: Vec<Asked>,
    not_money: Vec<String>,
    taken_back: Vec<String>,
    /// What the person answers to the questions.
    after: Vec<Value>,
    /// What was sold, or the amount of the cost, when all questions are answered.
    total: Decimal,
}

#[derive(Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
struct Asked {
    number: String,
    why: String,
}

fn exam() -> Exam {
    serde_json::from_str(include_str!("../exam/evening/sentences.json")).expect("the sentences")
}

impl Exam {
    fn lists(&self, sentence: &Sentence) -> Lists {
        Lists {
            accounts: self.accounts.clone(),
            people: self.people[&sentence.shop].clone(),
            places: self.places.clone(),
        }
    }

    fn check(&self, sentence: &Sentence, answer: &Answer) -> Result<Checked, Refused> {
        let lists = self.lists(sentence);
        check_whole(&cut_with(&sentence.sentence, &lists), &lists, answer)
    }
}

/// A blank as the file writes it.
fn written(blank: &Blank, amount: &Decimal) -> Value {
    let (goes_to, what, account, person, place) = match blank {
        Blank::DrawerNow => (GoesTo::DrawerNow, None, None, None, None),
        Blank::PaidOut {
            what,
            account,
            person,
            from,
        } => (
            GoesTo::PaidOut,
            Some(what),
            account.as_ref(),
            person.as_ref(),
            from.as_ref(),
        ),
        Blank::WalletIn { place } => (GoesTo::WalletIn, None, None, None, Some(place)),
        Blank::NotPaid { person } => (GoesTo::NotPaid, None, None, Some(person), None),
        Blank::OldDebtPaid { person, place } => (GoesTo::OldDebtsPaid, None, None, Some(person), place.as_ref()),
        Blank::ITook => (GoesTo::ITook, None, None, None, None),
        Blank::StaysForTomorrow => (GoesTo::StaysForTomorrow, None, None, None, None),
        Blank::SaidTotal => (GoesTo::SaidTotal, None, None, None, None),
        Blank::CostTotal {
            what,
            account,
            person,
            from,
        } => (
            GoesTo::CostTotal,
            Some(what),
            account.as_ref(),
            person.as_ref(),
            Some(from),
        ),
    };
    let mut written = json!({ "goes_to": goes_to, "amount": amount.normalized().to_string() });
    let (known, new) = match person {
        Some(Person::Known(name)) => (Some(name), None),
        Some(Person::New(name)) => (None, Some(name)),
        None => (None, None),
    };
    let fields = [
        ("what", what),
        ("account", account),
        ("person", known),
        ("new_person", new),
        ("place", place),
    ];
    for (field, text) in fields {
        if let Some(text) = text {
            written[field] = json!(text);
        }
    }
    written
}

/// An answer of the person, who types an amount or picks one.
fn typed(answer: &Value) -> (Blank, Decimal) {
    let text = |field: &str| answer[field].as_str().map(String::from);
    let blank = match answer["goes_to"].as_str() {
        Some("drawer_now") => Blank::DrawerNow,
        Some("i_took") => Blank::ITook,
        Some("paid_out") => Blank::PaidOut {
            what: text("what").expect("what was paid"),
            account: None,
            person: None,
            from: None,
        },
        Some("not_paid") => Blank::NotPaid {
            person: Person::Known(text("person").expect("a person")),
        },
        _ => panic!("no such answer in the exam: {answer}"),
    };
    (blank, text("amount").expect("an amount").parse().expect("an amount"))
}

fn blanks(checked: &Checked) -> Vec<(Blank, Decimal)> {
    let filled = checked.filled.iter();
    filled
        .map(|filled| (filled.blank.clone(), filled.amount.value().clone()))
        .collect()
}

fn total(sentence: &Sentence, blanks: Vec<(Blank, Decimal)>) -> Decimal {
    match sentence.answer.action {
        SlipAction::DayClose => evening(sentence.morning.clone(), blanks).sum().expect("a sum").sold,
        SlipAction::CostSave => match blanks.as_slice() {
            [(Blank::CostTotal { .. }, amount)] => amount.clone(),
            _ => panic!("sentence {} is one cost", sentence.no),
        },
        SlipAction::None => panic!("sentence {} has an action", sentence.no),
    }
}

fn texts(cut: &Cut, names: &[NumberName]) -> Vec<String> {
    names
        .iter()
        .map(|name| number(cut, *name).shown().to_string())
        .collect()
}

fn code(why: Question) -> String {
    serde_json::to_value(why)
        .expect("a name")
        .as_str()
        .expect("a name")
        .into()
}

#[test]
fn all_44_right_answers_give_the_right_blanks() {
    let exam = exam();
    let (mut may_be_saved, mut wait) = (0, 0);
    for (position, sentence) in exam.sentences.iter().enumerate() {
        let no = sentence.no;
        assert_eq!(no, position + 1);
        let cut = cut_with(&sentence.sentence, &exam.lists(sentence));
        let checked = exam.check(sentence, &sentence.answer).expect("a right answer");
        let filled: Vec<Value> = checked
            .filled
            .iter()
            .map(|f| written(&f.blank, f.amount.value()))
            .collect();
        assert_eq!(filled, sentence.blanks, "sentence {no}");
        let asks: Vec<Asked> = checked
            .open
            .iter()
            .map(|open| Asked {
                number: number(&cut, open.number).shown().to_string(),
                why: code(open.why),
            })
            .collect();
        assert_eq!(asks, sentence.asks, "sentence {no}");
        assert_eq!(texts(&cut, &checked.not_money), sentence.not_money, "sentence {no}");
        assert_eq!(texts(&cut, &checked.taken_back), sentence.taken_back, "sentence {no}");
        assert_eq!(checked.weak, [], "sentence {no}");

        assert_eq!(checked.may_be_saved(), sentence.asks.is_empty(), "sentence {no}");
        if checked.may_be_saved() {
            may_be_saved += 1;
            assert_eq!(sentence.after, Vec::<Value>::new(), "sentence {no}");
        } else {
            wait += 1;
        }
        let all = blanks(&checked)
            .into_iter()
            .chain(sentence.after.iter().map(typed))
            .collect();
        assert_eq!(total(sentence, all), sentence.total, "sentence {no}");
    }
    assert_eq!((may_be_saved, wait), (34, 10));
}

#[test]
fn the_44_sentences_are_mixed_as_planned() {
    let exam = exam();
    let count = |is_one: &dyn Fn(&Sentence) -> bool| exam.sentences.iter().filter(|sentence| is_one(sentence)).count();
    assert_eq!(exam.sentences.len(), 44);
    for (language, expected) in [("tagalog", 15), ("english", 12), ("mixed", 17)] {
        assert_eq!(count(&|sentence| sentence.language == language), expected, "{language}");
    }
    for (kind, expected) in [
        ("plain", 8),
        ("words", 8),
        ("short", 6),
        ("left_over", 5),
        ("counts", 4),
        ("correction", 4),
        ("new_name", 3),
        ("trick", 2),
        ("other_place", 4),
    ] {
        assert_eq!(count(&|sentence| sentence.kind == kind), expected, "{kind}");
    }
    assert_eq!(count(&|sentence| sentence.answer.action == SlipAction::DayClose), 38);
    assert_eq!(count(&|sentence| sentence.answer.action == SlipAction::CostSave), 6);
}

#[test]
fn two_languages_give_the_same_blanks() {
    let exam = exam();
    let without_words = |no: usize| -> Vec<Value> {
        let mut blanks = exam.sentences[no - 1].blanks.clone();
        for blank in &mut blanks {
            blank.as_object_mut().expect("a blank").remove("what");
        }
        blanks
    };
    assert_eq!(without_words(1), without_words(2));
    assert_eq!(without_words(3), without_words(4));
    assert_eq!(without_words(1), without_words(5));
}

#[test]
fn our_code_multiplies_for_three_washers() {
    let sentence = &exam().sentences[8];
    let cut = cut(&sentence.sentence);
    let offered = cut.numbers().find_map(|number| match &number.reading {
        Reading::Ask(Ask::Times { count, each, total }) => Some((*count, each.value().clone(), total.value().clone())),
        Reading::Ask(Ask::Amount | Ask::IsItMoney)
        | Reading::One(_)
        | Reading::Choose(_)
        | Reading::Apart { .. }
        | Reading::NotMoney(_)
        | Reading::Weak(_) => None,
    });
    assert_eq!(offered, Some((3, Decimal::from(400), Decimal::from(1_200))));
}

/// A line that fills a blank or asks, so without it a number of the sentence is open.
fn matters(line: &Line) -> bool {
    line.goes_to != GoesTo::NotMoney
}

#[test]
fn broken_answers_are_never_ready_to_save() {
    let exam = exam();
    let (mut broken, mut ready) = (0, 0);
    for sentence in &exam.sentences {
        let right = &sentence.answer;
        let last = right.lines.iter().rposition(matters).expect("a line");

        let mut left_out = right.clone();
        let dropped = left_out.lines.remove(last);
        let mut used_twice = right.clone();
        used_twice.lines.push(right.lines[0].clone());
        let mut made_up = right.clone();
        made_up.lines[last].number = "n99".parse().expect("a name");

        for (answer, number) in [
            (left_out, Some(dropped.number)),
            (used_twice, Some(right.lines[0].number)),
            (made_up, None),
        ] {
            broken += 1;
            let checked = exam.check(sentence, &answer);
            match (&checked, number) {
                (Ok(checked), Some(number)) => {
                    assert!(
                        checked.open.iter().any(|open| open.number == number),
                        "sentence {}",
                        sentence.no
                    );
                    ready += usize::from(checked.may_be_saved());
                }
                (Err(Refused::Number(_)), None) => {}
                _ => panic!("sentence {}: {checked:?}", sentence.no),
            }
        }
    }
    assert_eq!((broken, ready), (132, 0));
}
