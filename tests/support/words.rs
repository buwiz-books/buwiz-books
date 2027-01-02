//! What every test of a checked answer looks at, and the sum of its blanks.

#![allow(dead_code, reason = "each test file uses a part of it")]

use app::actions::day_sum::{DRAWER, Drawer, Evening, NotPaid, OldDebt, PaidOut, Said};
use app::words::numbers::{Amount, Ask, Cut, NotMoney, Number, NumberName, PieceKind, Reading};
use app::words::slip::{Answer, Blank, Checked, Lists, Person, Question, Refused, check};
use laravel::numeric::Decimal;
use regex::Regex;
use serde_json::{Value, json};
use std::sync::LazyLock;

pub fn cut(text: &str) -> Cut {
    cut_with(text, &lists())
}

pub fn cut_with(text: &str, lists: &Lists) -> Cut {
    app::words::numbers::cut(text, lists).expect("a text of a usual length")
}

pub fn lists() -> Lists {
    let list = |names: &[&str]| names.iter().map(ToString::to_string).collect();
    Lists {
        accounts: list(&["Cost of Goods Sold", "Helpers' Pay", "Operating Expenses"]),
        people: list(&["Dodong", "Tess"]),
        places: list(&[DRAWER, "box_at_home", "gcash", "bank"]),
    }
}

const COUNTED: [&str; 25] = [
    "sasakyan", "cars", "washer", "washers", "helper", "helpers", "tao", "orders", "motor", "tray", "sako", "kilo",
    "dosena", "pcs", "araw", "piraso", "box", "bag", "pack", "galon", "bote", "lata", "case", "bundle", "sakos",
];

fn is_end(piece: &PieceKind) -> bool {
    matches!(piece, PieceKind::Mark(',' | ';' | '.' | '!' | '?' | '\n'))
}

fn is_counted(piece: Option<&&PieceKind>) -> bool {
    matches!(piece, Some(PieceKind::Word(word)) if COUNTED.contains(&plainly(word.shown()).as_str()))
}

/// The number of a line in a list, as in "1. Yelo 90".
fn is_a_list_number(pieces: &[&PieceKind], at: usize) -> bool {
    let is_first = at == 0 || *pieces[at - 1] == PieceKind::Mark('\n');
    let is_short = matches!(pieces[at], PieceKind::Number(number) if matches!(plainly(number.shown()).as_bytes(), [b'1'..=b'9'] | [b'1'..=b'9', b'0'..=b'9']));
    let has_more = pieces.get(at + 2).is_some_and(|next| **next != PieceKind::Mark('\n'));
    is_first && is_short && has_more && matches!(pieces.get(at + 1), Some(PieceKind::Mark('.' | ')')))
}

/// The point after "Mr." ends no clause.
fn is_after_a_short_form(pieces: &[&PieceKind], at: usize) -> bool {
    let short = [
        "mr", "mrs", "ms", "dr", "gng", "g", "bb", "st", "sta", "sto", "no", "blk", "brgy", "ma",
    ];
    let before = at.checked_sub(1).map(|before| pieces[before]);
    matches!(pieces[at], PieceKind::Mark('.'))
        && matches!(before, Some(PieceKind::Word(word)) if short.contains(&plainly(word.shown()).as_str()))
}

/// A count in digits stands alone in its clause with its thing, or before an amount, and it is the only one. No clause
/// begins with an amount that has a name.
pub fn assert_counts_hide_nothing(cut: &Cut) {
    let all: Vec<&PieceKind> = cut.pieces.iter().map(|piece| &piece.kind).collect();
    let pieces = all
        .iter()
        .enumerate()
        .filter(|(at, _)| !is_after_a_short_form(&all, *at))
        .filter(|(at, _)| !is_a_list_number(&all, *at) && (*at == 0 || !is_a_list_number(&all, *at - 1)));
    let pieces: Vec<&PieceKind> = pieces.map(|(_, piece)| *piece).collect();
    let is_plain = |piece: &PieceKind| matches!(piece, PieceKind::Number(number) if plainly(number.shown()).chars().all(|sign| sign.is_ascii_digit() || sign == '.'));
    let is_sure = |piece: &PieceKind| matches!(piece, PieceKind::Number(number) if number.reading == Reading::NotMoney(NotMoney::Count));
    let is_no_amount = |piece: &PieceKind| matches!(piece, PieceKind::Number(number) if matches!(number.reading, Reading::NotMoney(_)));
    if !pieces.iter().any(|piece| is_plain(piece) && is_sure(piece)) {
        return;
    }
    let text: Vec<String> = cut.pieces.iter().map(|piece| format!("{:?}", piece.kind)).collect();
    let mut counts = 0;
    for clause in pieces.split(|piece| is_end(piece)) {
        for (at, _) in clause.iter().enumerate().filter(|(_, piece)| is_plain(piece)) {
            let is_na = matches!(clause.get(at + 1), Some(PieceKind::Word(word)) if plainly(word.shown()) == "na");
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
            let is_small = |piece: &&PieceKind| matches!(piece, PieceKind::Word(word) if small.contains(&plainly(word.shown()).as_str()));
            let rest = &clause[at + 1 + usize::from(is_na)..];
            assert!(others || rest.iter().skip(1).all(is_small), "{text:#?}");
        }
        let named_amount = matches!(clause, [first, PieceKind::Word(next), ..] if is_plain(first)
            && !is_no_amount(first) && !is_counted(clause.get(1))
            && !["each", "apiece", "ea", "tig", "tag", "tagda", "per", "kada", "bawat", "x", "×", "times", "na"].contains(&plainly(next.shown()).as_str()));
        assert!(!named_amount, "{text:#?}");
    }
    assert!(counts <= 1, "{text:#?}");
}

/// A whole clause that is a date, in small letters with a space between its pieces. Without a year and without a word
/// before it, it is only sure at the start of a line.
static DATE: LazyLock<Regex> = LazyLock::new(|| {
    let sure = "january|february|march|july|august|september|october|november|december|feb|apr|jul|aug|sep|sept|oct|nov|dec|\
                enero|pebrero|marso|abril|hunyo|hulyo|agosto|setyembre|septyembre|oktubre|nobyembre|disyembre|\
                ene|peb|abr|hun|hul|okt|nob";
    let any = format!("{sure}|jan|mar|april|may|mayo|june|jun|ago|set|dis");
    let (day, year) = (
        r"(?:ika-?)?\d{1,2}(?:st|nd|rd|th)?(?:-\d{1,2})?",
        r"(?P<year>(?: ,)? 20[23]\d)",
    );
    // "n" is a number that is no date, and "₱n" one that has its money mark in itself.
    let mark = r"(?: (?:₱|p|php|[a-z]*(?:pesos?|pisos?|pisong))(?: \.)?)";
    let amount = format!("(?:{mark}+ ₱?n{mark}*| ₱n{mark}*| n{mark}+)?");
    let lead = "(?P<lead>(?:noong|on|petsa|date|today is|ngayon ay) )?";
    let range = format!("(?: (?:to|hanggang) {day})?");
    Regex::new(&format!(
        r"^{lead}(?:(?:(?:{sure})(?: \.)? {day}{range}|(?:ika )?{day}(?: ng)? (?:{sure})){amount}|(?:(?:{any})(?: \.)? {day}{range}|(?:ika )?{day}(?: ng)? (?:{any})(?: \.)?){year}|\d+[/-]\d+(?P<whole>[/-]\d+)?{amount})$"
    ))
    .expect("a pattern")
});

/// What is no money says so itself: a time by its mark, a percent by its sign, a label by its word, and a date by a whole
/// clause.
fn assert_what_is_no_money_says_it(cut: &Cut) {
    let text = |piece: &PieceKind| match piece {
        PieceKind::Number(number) => plainly(number.shown()),
        PieceKind::Word(word) => plainly(word.shown()),
        PieceKind::Mark(sign) => sign.to_string(),
    };
    let pieces: Vec<&PieceKind> = cut.pieces.iter().map(|piece| &piece.kind).collect();
    let texts: Vec<String> = pieces.iter().map(|piece| text(piece)).collect();
    // The same pieces, where only the numbers of a date have their own text.
    let dated = pieces.iter().zip(&texts).map(|(piece, text)| match piece {
        PieceKind::Number(number) if number.reading != Reading::NotMoney(NotMoney::Date) => {
            if text.contains(['₱', 'p']) { "₱n" } else { "n" }
        }
        PieceKind::Word(_) => text.trim_end_matches('.'),
        PieceKind::Number(_) | PieceKind::Mark(_) => text,
    });
    let dated: Vec<&str> = dated.collect();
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
                ["#", "table", "mesa", "room", "kwarto", "no"].contains(&before)
                    || is_a_list_number(&pieces, position)
                    || (before == "." && at(position.checked_sub(2)) == "no")
            }
            NotMoney::Date => {
                let ends: Vec<usize> = (0..pieces.len())
                    .filter(|at| is_end(pieces[*at]) || (*at > 0 && is_a_list_number(&pieces, *at - 1)))
                    .collect();
                let starts = ends.iter().rev().filter(|end| **end < position).map(|end| end + 1);
                let stops = ends.iter().filter(|end| **end > position).copied();
                let starts: Vec<usize> = starts.chain([0]).take(3).collect();
                let stops: Vec<usize> = stops.chain([pieces.len()]).take(2).collect();
                let is_sure = |start: usize, stop: usize| {
                    DATE.captures(&dated[start..stop].join(" ")).is_some_and(|date| {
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
        assert_eq!(
            number.reading,
            Reading::One(filled.amount.clone()),
            "{}",
            number.shown()
        );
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

/// The same text typed in another way. It says the same.
type Typing = (&'static str, fn(&str) -> String);

pub const IN_FULL_WIDTH: Typing = ("in full width", |text| {
    let wide = |sign: char| match sign {
        _ if sign.is_ascii_alphanumeric() => char::from_u32(sign as u32 + 0xFEE0).expect("a full-width sign"),
        _ => sign,
    };
    text.chars().map(wide).collect()
});

pub const WITH_UNSEEN_SIGNS: Typing = ("with unseen signs", |text| {
    let mut typed = String::new();
    let mut unseen = [
        '\u{200B}', '\u{200D}', '\u{AD}', '\u{200C}', '\u{2060}', '\u{FEFF}', '\u{200E}',
    ]
    .into_iter()
    .cycle();
    for sign in text.chars() {
        let is_inside = typed.chars().last().is_some_and(|last| !last.is_whitespace()) && !sign.is_whitespace();
        typed.extend(is_inside.then(|| unseen.next()).flatten());
        typed.push(sign);
    }
    typed
});

pub const WITH_OTHER_SPACES: [Typing; 2] = [
    ("with two spaces", |text| text.replace(' ', "  ")),
    ("with tabs", |text| text.replace(' ', "\t")),
];

pub const WITH_A_SPACE_AFTER_IT: [Typing; 3] = [
    ("a space after it", |text| format!("{text} ")),
    ("a line end after it", |text| format!("{text}\n")),
    ("a line end of two signs after it", |text| format!("{text} \r\n")),
];

/// The same text, where a sign or a capital can make our code ask more.
pub const WITH_A_FULL_STOP: Typing = ("a full stop after it", |text| format!("{text}."));
pub const IN_CAPITALS: Typing = ("in capitals", str::to_uppercase);

/// A text that is shown, in the plain form of every typing.
fn plainly(text: &str) -> String {
    let plain = |sign: char| match sign {
        '\u{FF01}'..='\u{FF5E}' => char::from_u32(sign as u32 - 0xFEE0),
        '\u{200B}'..='\u{200E}' | '\u{AD}' | '\u{2060}' | '\u{FEFF}' => None,
        _ => Some(sign),
    };
    let text: String = text.chars().filter_map(plain).collect();
    text.to_lowercase()
}

/// A sign that nobody sees, as the debug form writes it.
static ESCAPED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\\u\{[0-9a-f]+\}").expect("a pattern"));

/// What is said about each number: how it is read, and where the answer puts it. Nothing is said about one that is asked.
fn found(cut: &Cut, checked: &Checked) -> Vec<(String, Option<String>)> {
    let place = |name: NumberName| {
        let filled = checked.filled.iter().find(|filled| filled.number == name);
        let others = [
            (&checked.not_money, "not money"),
            (&checked.taken_back, "taken back"),
            (&checked.weak, "weak"),
        ];
        let other = others.iter().find(|(names, _)| names.contains(&name));
        filled
            .map(|filled| plainly(&ESCAPED.replace_all(&format!("{:?}", filled.blank), "")))
            .or(other.map(|(_, place)| (*place).to_string()))
    };
    cut.numbers()
        .map(|number| (in_short(&number.reading), place(number.name)))
        .collect()
}

/// Typed in this way, every number of the text is read the same and every question is the same.
pub fn assert_the_same((how, typing): Typing, text: &str, lists: &Lists, answer: &Answer) {
    let typed = typing(text);
    if typed.chars().count() > 4_000 {
        return;
    }
    let (first, second) = (cut_with(text, lists), cut_with(&typed, lists));
    let (one, other) = (check_whole(&first, lists, answer), check_whole(&second, lists, answer));
    let (Ok(one), Ok(other)) = (&one, &other) else {
        assert_eq!(one, other, "{how}: {text:?}");
        return;
    };
    assert_eq!(found(&first, one), found(&second, other), "{how}: {text:?}");
    // What is told about a number has the words as they were typed.
    let asked = |checked: &Checked| -> Vec<(NumberName, Question)> {
        checked.open.iter().map(|open| (open.number, open.why)).collect()
    };
    assert_eq!(asked(one), asked(other), "{how}: {text:?}");
}

/// Typed in this way, every number of the text is read and placed the same, or it is asked.
pub fn assert_the_same_or_asked((how, typing): Typing, text: &str, lists: &Lists, answer: &Answer) {
    let typed = typing(text);
    if typed.chars().count() > 4_000 {
        return;
    }
    let (first, second) = (cut_with(text, lists), cut_with(&typed, lists));
    let (one, other) = (check_whole(&first, lists, answer), check_whole(&second, lists, answer));
    let (Ok(one), Ok(other)) = (&one, &other) else {
        assert_eq!(one, other, "{how}: {text:?}");
        return;
    };
    assert!(one.may_be_saved() || !other.may_be_saved(), "{how}: {text:?}");
    // Beside another number that is asked now, this one is no longer the second one for its blank.
    let is_about_two = |number: &Number| {
        let why = one.open.iter().find(|open| open.number == number.name);
        why.is_some_and(|open| matches!(open.why, Question::TwoForOneBlank | Question::InBothLists))
    };
    let (found, other) = (found(&first, one), found(&second, other));
    assert_eq!(found.len(), other.len(), "{how}: {text:?}");
    for (number, (one, other)) in first.numbers().zip(found.iter().zip(&other)) {
        let is_surer = other.1.is_some() && one != other;
        assert!(
            !is_surer || (is_about_two(number) && one.0 == other.0),
            "{how}: {text:?} {one:?} {other:?}"
        );
    }
}

pub fn assert_every_typing(text: &str, lists: &Lists, answer: &Answer) {
    let the_same = [IN_FULL_WIDTH, WITH_UNSEEN_SIGNS];
    let spaces = WITH_OTHER_SPACES.into_iter().chain(WITH_A_SPACE_AFTER_IT);
    for typing in the_same.into_iter().chain(spaces) {
        assert_the_same(typing, text, lists, answer);
    }
    for typing in [WITH_A_FULL_STOP, IN_CAPITALS] {
        assert_the_same_or_asked(typing, text, lists, answer);
    }
}

/// With "pesos" after any of its numbers, a text has all its numbers, and that one is money or it is asked.
pub fn assert_pesos_hide_nothing(text: &str, lists: &Lists) {
    let plain = cut_with(text, lists);
    let shown = |cut: &Cut| {
        cut.numbers()
            .map(|number| number.shown().to_string())
            .collect::<Vec<_>>()
    };
    let numbers = plain
        .pieces
        .iter()
        .filter(|piece| matches!(piece.kind, PieceKind::Number(_)));
    for (position, piece) in numbers.enumerate() {
        let (before, after) = text.split_at(piece.at.end);
        let typed = format!("{before} pesos {after}");
        let other = cut_with(&typed, lists);
        assert!(other.numbers().count() >= plain.numbers().count(), "{typed:?}");
        let all = shown(&other).join(" ");
        let is_kept = |number: &String| {
            number
                .split_whitespace()
                .all(|word| all.contains(word.trim_end_matches(',')))
        };
        assert!(shown(&plain).iter().all(is_kept), "{typed:?} {all:?}");
        let number = other.numbers().nth(position).expect("the same number");
        let is_money = match number.reading {
            Reading::One(_) | Reading::Choose(_) | Reading::Apart { .. } | Reading::Ask(_) => true,
            Reading::NotMoney(_) | Reading::Weak(_) => false,
        };
        assert!(is_money, "{typed:?} {:?}", number.reading);
    }
}

/// The checked answer about a closing, which is the same for every typing of the sentence.
pub fn closing(sentence: &str, lines: &Value) -> Checked {
    assert_every_typing(sentence, &lists(), &answer("day.close", lines));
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
