//! What every test of a checked answer looks at, and the sum of its blanks.

#![allow(dead_code, reason = "each test file uses a part of it")]

use app::actions::day_sum::{DRAWER, Drawer, Evening, NotPaid, OldDebt, PaidOut, Said};
use app::words::numbers::{Amount, Ask, Cut, NotMoney, Number, NumberName, PieceKind, Reading};
use app::words::slip::{Answer, Blank, Checked, Lists, Person, Refused, check};
use laravel::numeric::Decimal;
use regex::Regex;
use serde_json::{Value, json};
use std::sync::LazyLock;

pub fn cut(text: &str) -> Cut {
    cut_with(text, &lists())
}

pub fn cut_with(text: &str, lists: &Lists) -> Cut {
    app::words::numbers::cut(text, &lists.people).expect("a text of a usual length")
}

pub fn lists() -> Lists {
    let list = |names: &[&str]| names.iter().map(ToString::to_string).collect();
    Lists {
        accounts: list(&["Cost of Goods Sold", "Helpers' Pay", "Operating Expenses"]),
        people: list(&["Dodong", "Tess"]),
        places: list(&[DRAWER, "box_at_home", "gcash", "bank"]),
    }
}

/// Things that the tests count.
const COUNTED: [&str; 16] = [
    "sasakyan", "cars", "washer", "washers", "helper", "helpers", "tao", "orders", "motor", "tray", "sako", "kilo",
    "dosena", "pcs", "araw", "piraso",
];

fn is_end(piece: &PieceKind) -> bool {
    matches!(piece, PieceKind::Mark(',' | ';' | '.' | '!' | '?' | '\n'))
}

fn is_counted(piece: Option<&&PieceKind>) -> bool {
    matches!(piece, Some(PieceKind::Word(word)) if COUNTED.contains(&word.text.to_lowercase().as_str()))
}

/// A count in digits stands alone in its clause with its thing, or before an amount, and it is the only one. No clause
/// begins with an amount that has a name.
pub fn assert_counts_hide_nothing(cut: &Cut) {
    let pieces: Vec<&PieceKind> = cut.pieces.iter().map(|piece| &piece.kind).collect();
    let is_plain = |piece: &PieceKind| matches!(piece, PieceKind::Number(number) if number.text.chars().all(|sign| sign.is_ascii_digit() || sign == '.'));
    let is_sure = |piece: &PieceKind| matches!(piece, PieceKind::Number(number) if number.reading == Reading::NotMoney(NotMoney::Count));
    if !pieces.iter().any(|piece| is_plain(piece) && is_sure(piece)) {
        return;
    }
    let text: Vec<String> = cut.pieces.iter().map(|piece| format!("{:?}", piece.kind)).collect();
    let mut counts = 0;
    for clause in pieces.split(|piece| is_end(piece)) {
        for (at, _) in clause.iter().enumerate().filter(|(_, piece)| is_plain(piece)) {
            let is_na = matches!(clause.get(at + 1), Some(PieceKind::Word(word)) if word.text == "na");
            counts += usize::from(is_counted(clause.get(at + 1 + usize::from(is_na))));
            if !is_sure(clause[at]) {
                continue;
            }
            let others = clause[at + 1..]
                .iter()
                .any(|piece| matches!(piece, PieceKind::Number(_)));
            let has_only_a_name_before = at == 0 || (at == 1 && others && matches!(clause[0], PieceKind::Word(_)));
            assert!(has_only_a_name_before, "{text:#?}");
            let small = ["na", "po", "lang", "naman", "today", "ngayon", "kanina", "kahapon"];
            let is_small =
                |piece: &&PieceKind| matches!(piece, PieceKind::Word(word) if small.contains(&word.text.as_str()));
            let rest = &clause[at + 1 + usize::from(is_na)..];
            assert!(others || rest.iter().skip(1).all(is_small), "{text:#?}");
        }
        let named_amount = matches!(clause, [first, PieceKind::Word(next), ..] if is_plain(first)
            && !is_sure(first) && !is_counted(clause.get(1))
            && !["each", "apiece", "per", "kada", "bawat", "x", "times", "na"].contains(&next.text.as_str()));
        assert!(!named_amount, "{text:#?}");
    }
    assert!(counts <= 1, "{text:#?}");
}

/// A whole clause that is a date, in small letters with a space between its pieces. Without a year and without a word
/// before it, it is only sure at the start of a line.
static DATE: LazyLock<Regex> = LazyLock::new(|| {
    let sure = "january|february|march|july|august|september|october|november|december|feb|apr|jul|aug|sep|sept|oct|nov|dec|\
                enero|pebrero|marso|abril|hunyo|hulyo|agosto|setyembre|oktubre|nobyembre|disyembre";
    let any = format!("{sure}|jan|mar|april|may|mayo|june|jun");
    let (day, year) = (r"(?:ika-?)?\d{1,2}(?:st|nd|rd|th)?", r"(?P<year>(?: ,)? 20[23]\d)");
    let amount =
        r"(?: (?:₱|p\.?|php\.?) [\d,.]+| (?:p|php)[\d,.]+| [\d,.]+ (?:₱|p|php|piso|pesos?)| [\d,.]+(?:p|php|pesos?))?";
    let lead = "(?P<lead>(?:noong|on|petsa|date|today is|ngayon ay) )?";
    Regex::new(&format!(
        r"^{lead}(?:(?:(?:{sure})\.? {day}|(?:ika )?{day}(?: ng)? (?:{sure})){amount}|(?:(?:{any})\.? {day}|(?:ika )?{day}(?: ng)? (?:{any})){year}|\d+[/-]\d+(?P<whole>[/-]\d+)?{amount})$"
    ))
    .expect("a pattern")
});

/// What is no money says so itself: a time by its mark, a percent by its sign, a label by its word, and a date by a whole
/// clause.
fn assert_what_is_no_money_says_it(cut: &Cut) {
    let text = |piece: &PieceKind| match piece {
        PieceKind::Number(number) => number.text.to_lowercase(),
        PieceKind::Word(word) => word.text.to_lowercase(),
        PieceKind::Mark(sign) => sign.to_string(),
    };
    let pieces: Vec<&PieceKind> = cut.pieces.iter().map(|piece| &piece.kind).collect();
    let texts: Vec<String> = pieces.iter().map(|piece| text(piece)).collect();
    let at = |position: Option<usize>| position.and_then(|at| texts.get(at)).map_or("", String::as_str);
    for (position, piece) in pieces.iter().enumerate() {
        let PieceKind::Number(number) = piece else { continue };
        let Reading::NotMoney(why) = number.reading else {
            continue;
        };
        let (before, own) = (at(position.checked_sub(1)), texts[position].as_str());
        let after = [1, 2, 3].map(|distance| at(Some(position + distance)));
        let says_it = match why {
            // See `assert_counts_hide_nothing`.
            NotMoney::Count => true,
            NotMoney::Time => {
                own.contains(':')
                    || own.starts_with("alas")
                    || own.ends_with("am")
                    || own.ends_with("pm")
                    || before == "alas"
                    || ["am", "pm", "o'clock"].contains(&after[0])
                    || matches!(after, ["a" | "p", ".", "m"])
                    || (own.ends_with(['a', 'p']) && matches!(after, [".", "m", _]))
            }
            NotMoney::Percent => ["%", "percent", "porsyento", "porsiyento"].contains(&after[0]),
            NotMoney::Label => {
                ["#", "table", "mesa", "no"].contains(&before) || (before == "." && at(position.checked_sub(2)) == "no")
            }
            NotMoney::Date => {
                let ends: Vec<usize> = (0..pieces.len()).filter(|at| is_end(pieces[*at])).collect();
                let starts = ends.iter().rev().filter(|end| **end < position).map(|end| end + 1);
                let stops = ends.iter().filter(|end| **end > position).copied();
                let starts: Vec<usize> = starts.chain([0]).take(2).collect();
                let stops: Vec<usize> = stops.chain([pieces.len()]).take(2).collect();
                let is_sure = |start: usize, stop: usize| {
                    DATE.captures(&texts[start..stop].join(" ")).is_some_and(|date| {
                        let is_at_the_start = start == 0 || texts[start - 1] == "\n";
                        is_at_the_start || ["lead", "year", "whole"].iter().any(|part| date.name(part).is_some())
                    })
                };
                starts
                    .iter()
                    .any(|start| stops.iter().any(|stop| is_sure(*start, *stop)))
            }
        };
        assert!(says_it, "{texts:?} {why:?}");
    }
}

/// Checks an answer, and then that every number of the sentence is in the result once and nothing else is.
pub fn check_whole(cut: &Cut, lists: &Lists, answer: &Answer) -> Result<Checked, Refused> {
    assert_counts_hide_nothing(cut);
    assert_what_is_no_money_says_it(cut);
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
    assert_counts_hide_nothing(&numbers);
    assert_what_is_no_money_says_it(&numbers);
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
        Reading::Ask(Ask::Amount | Ask::IsItMoney) => "ask".into(),
        Reading::NotMoney(NotMoney::Time) => "time".into(),
        Reading::NotMoney(NotMoney::Date) => "date".into(),
        Reading::NotMoney(NotMoney::Percent) => "percent".into(),
        Reading::NotMoney(NotMoney::Count) => "count".into(),
        Reading::NotMoney(NotMoney::Label) => "label".into(),
        Reading::Weak(amount) => format!("weak {}", text(amount)),
    }
}
