//! What every test of a checked answer looks at, and the sum of its blanks.

#![allow(dead_code, reason = "each test file uses a part of it")]

use app::actions::day_sum::{DRAWER, Drawer, Evening, NotPaid, OldDebt, PaidOut, Said};
use app::words::numbers::{Amount, Ask, Cut, NotMoney, Number, NumberName, Reading};
use app::words::slip::{Answer, Blank, Checked, Lists, Person, Refused, check};
use laravel::numeric::Decimal;
use serde_json::{Value, json};

pub fn cut(text: &str) -> Cut {
    app::words::numbers::cut(text).expect("a text of a usual length")
}

pub fn lists() -> Lists {
    let list = |names: &[&str]| names.iter().map(ToString::to_string).collect();
    Lists {
        accounts: list(&["Cost of Goods Sold", "Helpers' Pay", "Operating Expenses"]),
        people: list(&["Dodong", "Tess"]),
        places: list(&[DRAWER, "box_at_home", "gcash", "bank"]),
    }
}

/// Checks an answer, and then that every number of the sentence is in the result once and nothing else is.
pub fn check_whole(cut: &Cut, lists: &Lists, answer: &Answer) -> Result<Checked, Refused> {
    let checked = check(cut, lists, answer)?;
    let filled = checked.filled.iter().map(|filled| filled.number);
    let open = checked.open.iter().map(|open| open.number);
    let others = [&checked.not_money, &checked.taken_back, &checked.weak];
    let mut found: Vec<NumberName> = filled
        .chain(open)
        .chain(others.into_iter().flatten().copied())
        .collect();
    found.sort();
    let in_the_sentence: Vec<NumberName> = cut.numbers().map(|number| number.name).collect();
    assert_eq!(found, in_the_sentence);
    for filled in &checked.filled {
        let number = number(cut, filled.number);
        assert_eq!(number.reading, Reading::One(filled.amount.clone()), "{}", number.text);
    }
    if checked.may_be_saved() {
        assert!(checked.open.is_empty() && !checked.filled.is_empty());
    }
    Ok(checked)
}

pub fn number(cut: &Cut, name: NumberName) -> &Number {
    cut.numbers()
        .find(|number| number.name == name)
        .expect("a number of the sentence")
}

pub fn answer(action: &str, lines: &Value) -> Answer {
    Answer::read(&json!({ "action": action, "lines": lines }).to_string()).expect("a right shape")
}

/// The checked answer about a closing.
pub fn closing(sentence: &str, lines: &Value) -> Checked {
    check_whole(&cut(sentence), &lists(), &answer("day.close", lines)).expect("an answer about this sentence")
}

/// The blanks as the sum of an evening takes them.
pub fn evening(morning: Option<Decimal>, blanks: impl IntoIterator<Item = (Blank, Decimal)>) -> Evening {
    let mut evening = Evening::default();
    let (mut now, mut stays) = (None, None);
    for (blank, amount) in blanks {
        match blank {
            Blank::DrawerNow => now = Some(amount),
            Blank::PaidOut { from, .. } => evening.paid_out.push(PaidOut {
                from: from.unwrap_or(DRAWER.into()),
                amount,
            }),
            Blank::WalletIn { place } => evening.said.push(Said { place, amount }),
            Blank::NotPaid { person } => evening.not_paid.push(NotPaid {
                person: name(person),
                amount,
            }),
            Blank::OldDebtPaid { person, place } => evening.old_debts.push(OldDebt {
                person: name(person),
                place: place.unwrap_or(DRAWER.into()),
                amount,
            }),
            Blank::ITook => evening.i_took = amount,
            Blank::StaysForTomorrow => stays = Some(amount),
            Blank::SaidTotal => evening.said_total = Some(amount),
            Blank::CostTotal { .. } => panic!("a cost is not a part of an evening"),
        }
    }
    evening.drawer = now.map(|now| Drawer {
        morning: morning.expect("a morning for a drawer"),
        now,
        stays,
    });
    evening
}

fn name(person: Person) -> String {
    match person {
        Person::Known(name) | Person::New(name) => name,
    }
}

/// How the numbers of a text are read, in short: "1500", "weak 1", "327 or 3.27", "3 x 500 = 1500", "ask", "count".
pub fn readings(text: &str) -> Vec<String> {
    let numbers = cut(text);
    numbers.numbers().map(|number| in_short(&number.reading)).collect()
}

fn in_short(reading: &Reading) -> String {
    let text = |amount: &Amount| amount.value().normalized().to_string();
    match reading {
        Reading::One(amount) => text(amount),
        Reading::Choose([first, second]) => format!("{} or {}", text(first), text(second)),
        Reading::Apart {
            joined,
            apart: [first, second],
        } => {
            format!("{} or {} and {}", text(joined), text(first), text(second))
        }
        Reading::Ask(Ask::Times { count, each, total }) => format!("{count} x {} = {}", text(each), text(total)),
        Reading::Ask(Ask::Amount) => "ask".into(),
        Reading::NotMoney(NotMoney::Time) => "time".into(),
        Reading::NotMoney(NotMoney::Date) => "date".into(),
        Reading::NotMoney(NotMoney::Percent) => "percent".into(),
        Reading::NotMoney(NotMoney::Count) => "count".into(),
        Reading::NotMoney(NotMoney::Label) => "label".into(),
        Reading::Weak(amount) => format!("weak {}", text(amount)),
    }
}
