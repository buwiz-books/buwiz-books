//! The numbers of a text, by the table "How a number is read" in docs/plans/blueprint/steps/step-1.md.

use app::words::numbers::{Ask, Cut, PieceKind, Reading, TooLong};
use laravel::numeric::Decimal;
use proptest::prelude::*;
use serde_json::json;
use std::time::{Duration, Instant};

#[path = "support/words.rs"]
mod words;
use words::{answer, assert_every_typing, assert_pesos_hide_nothing, cut, lists, readings};

fn amount(text: &str) -> Decimal {
    text.parse().expect("an amount")
}

/// Each row is a text and how all its numbers are read.
fn assert_read(rows: &[(&str, &[&str])]) {
    for (text, expected) in rows {
        assert_eq!(readings(text), *expected, "{text}");
        assert_every_typing(text, &lists(), &answer("day.close", &json!([])));
        assert_pesos_hide_nothing(text, &lists());
        assert_whole(text, &cut(text));
    }
}

/// A letter or a digit that somebody sees. The fillers of Hangul are letters without a shape.
fn is_seen(sign: char) -> bool {
    sign.is_alphanumeric() && !matches!(sign, '\u{115F}' | '\u{1160}' | '\u{3164}' | '\u{FFA0}')
}

/// Every sign of the text that somebody sees is in exactly one piece, and every digit is in a number.
fn assert_whole(text: &str, cut: &Cut) {
    let mut end = 0;
    for piece in &cut.pieces {
        assert!(piece.at.start >= end && piece.at.end > piece.at.start, "{text:?}");
        let between = text.get(end..piece.at.start).expect("whole letters");
        assert!(!between.contains(is_seen), "{text:?}");
        let inside = text.get(piece.at.clone()).expect("whole letters");
        match &piece.kind {
            PieceKind::Number(number) => assert_eq!(number.shown(), inside),
            PieceKind::Word(word) => {
                assert_eq!(word.shown(), inside);
                assert!(!inside.contains(char::is_numeric), "{text:?}");
            }
            PieceKind::Mark(_) => assert!(!inside.contains(char::is_alphanumeric), "{text:?}"),
        }
        end = piece.at.end;
    }
    assert!(!text[end..].contains(is_seen), "{text:?}");
    for (position, number) in cut.numbers().enumerate() {
        assert_eq!(number.name.to_string(), format!("n{}", position + 1));
    }
    for (position, word) in cut.words().enumerate() {
        assert_eq!(word.name.to_string(), format!("w{}", position + 1));
    }
}

#[test]
fn digits_in_every_common_form() {
    assert_read(&[
        ("3,270", &["3270"]),
        ("3270", &["3270"]),
        ("₱3,270", &["3270"]),
        ("₱ 3,270", &["3270"]),
        ("P3,270", &["3270"]),
        ("Php 3270", &["3270"]),
        ("PHP3270", &["3270"]),
        ("3270 pesos", &["3270"]),
        ("90php", &["90"]),
        ("3,270.50", &["3270.5"]),
        ("90.50", &["90.5"]),
        ("3,270.5", &["3270.5"]),
        ("1,234,567", &["1234567"]),
        ("1.5k", &["1500"]),
        ("3.2K", &["3200"]),
        ("2k", &["2000"]),
        ("1.25k", &["1250"]),
        ("3 libo", &["3000"]),
        ("5 daan", &["500"]),
        ("3 thousand", &["3000"]),
        ("0", &["0"]),
        ("３，２７０", &["3270"]),
        ("Kaha:3,270.", &["3270"]),
        ("kaha...3,270", &["3270"]),
        ("(500)", &["500"]),
        ("Market - 1500", &["1500"]),
        ("Palengke,1500", &["1500"]),
        ("₱500 ₱90", &["500", "90"]),
        ("P500 P90", &["500", "90"]),
        ("500\n500", &["500", "500"]),
    ]);
    // The name of the money is a word, and its sign is a mark.
    assert_eq!(cut("₱3,270").numbers().next().expect("a number").shown(), "3,270");
}

#[test]
fn tagalog_number_words() {
    assert_read(&[
        ("tatlong libo dalawang daan at pitumpu", &["3270"]),
        ("isang libo't limang daan", &["1500"]),
        ("isang libo at limang daan", &["1500"]),
        ("limandaan", &["500"]),
        ("limang daan", &["500"]),
        ("apat na raan", &["400"]),
        ("siyam na raan at limampu", &["950"]),
        ("sanlibo", &["1000"]),
        ("sanlibo't sandaan", &["1100"]),
        ("sandaan at limampu", &["150"]),
        ("dalawampu't lima", &["25"]),
        ("dalawampu at lima", &["25"]),
        ("labing-isa", &["11"]),
        ("labinlimang libo", &["15000"]),
        ("SIYAMNAPU", &["90"]),
        ("isang libo’t limang daan", &["1500"]),
        ("sampung libo", &["10000"]),
    ]);
}

#[test]
fn spanish_style_and_english_words() {
    assert_read(&[
        ("mil kinyentos", &["1500"]),
        ("dos mil", &["2000"]),
        ("tres mil dosyentos setenta", &["3270"]),
        ("nobenta", &["90"]),
        ("bente singko", &["25"]),
        ("trenta y singko", &["35"]),
        ("dos siyentos", &["200"]),
        ("siyento singkwenta", &["150"]),
        ("three thousand two hundred seventy", &["3270"]),
        ("one thousand five hundred", &["1500"]),
        ("one hundred and fifty", &["150"]),
        ("a hundred", &["100"]),
        ("a thousand", &["1000"]),
        ("twenty-five", &["25"]),
        ("twenty five thousand", &["25000"]),
        ("ninety", &["90"]),
        // "Once" is an English word, and "daan" is a road.
        ("once sa daan", &[]),
    ]);
}

#[test]
fn unclear_numbers_are_asked() {
    assert_read(&[
        ("3,27", &["327 or 3.27"]),
        ("3.270", &["3270 or 3.27"]),
        ("3.2", &["3200 or 3.2"]),
        ("3 270", &["3270 or 3 and 270"]),
        ("3\u{A0}270", &["3270 or 3 and 270"]),
        ("Kaha 8 500", &["8500 or 8 and 500"]),
        ("Kaha 8  500", &["8500 or 8 and 500"]),
        ("1k5", &["1500 or 1005"]),
        ("seven eighty", &["780 or 7.8"]),
        ("seven eighty five", &["785 or 7.85"]),
        ("one five", &["1500 or 15"]),
        ("3x500", &["3 x 500 = 1500"]),
        ("3 x 500", &["3 x 500 = 1500"]),
        ("3×500", &["3 x 500 = 1500"]),
        ("3 × 500", &["3 x 500 = 1500"]),
        ("3@500", &["3 x 500 = 1500"]),
        ("1,500 x 2", &["2 x 1500 = 3000"]),
        ("tatlong washer tig-400", &["count", "3 x 400 = 1200"]),
        ("tatlong washer, tig-apat na raan", &["count", "3 x 400 = 1200"]),
        ("3 washers, 400 each", &["ask", "ask"]),
        ("3 x ₱30", &["3 x 30 = 90"]),
        ("3x₱500", &["3 x 500 = 1500"]),
        ("3x P500", &["3 x 500 = 1500"]),
        ("3x Php 500", &["3 x 500 = 1500"]),
        ("3X ₱500", &["3 x 500 = 1500"]),
        ("3×₱500", &["3 x 500 = 1500"]),
        ("3 x Php 30", &["3 x 30 = 90"]),
        ("20 sasakyan. Sweldo tig-400", &["count", "ask"]),
        ("tig-400", &["ask"]),
        ("tiglimandaan", &["ask"]),
        ("400 each", &["ask"]),
        ("400 pesos each", &["ask"]),
        ("bawat washer 400", &["ask"]),
        ("kalahati", &["ask"]),
        ("isang libo at kalahati", &["ask"]),
        ("half", &["ask"]),
        ("12 500", &["ask"]),
        ("500 500", &["ask"]),
        ("3 270 500", &["ask"]),
        ("7 80", &["ask"]),
        ("one 50", &["ask"]),
        ("3 libo 270", &["ask"]),
        ("nobenta tatlong daan", &["ask"]),
        ("limandaan at isang libo", &["ask"]),
        ("limampu at tatlong libo", &["ask"]),
        ("isang libo tatlo", &["ask"]),
        ("labing apat", &["ask"]),
        ("apat na pu", &["ask"]),
        ("three zero zero", &["ask"]),
        ("3 million", &["ask"]),
        ("3 k", &["ask"]),
        ("-500", &["ask"]),
        ("−500", &["ask"]),
        ("-₱500", &["ask"]),
        ("-₱ 500", &["ask"]),
        ("-Php 500", &["ask"]),
        ("-\u{200B}500", &["ask"]),
        ("-\u{200B}₱\u{200B}500", &["ask"]),
        ("Market-Php 500", &["ask"]),
        ("₱-500", &["ask", "ask"]),
        ("500-", &["ask"]),
        ("500 pesos-", &["ask"]),
        ("Market—500", &["ask"]),
        ("Market - ₱1,500", &["1500"]),
        ("Market-1500", &["ask"]),
        ("+500", &["ask"]),
        (".50", &["ask"]),
        ("3 ,270", &["3", "ask"]),
        ("500-600", &["ask"]),
        ("500+90", &["ask"]),
        ("500;90", &["ask"]),
        ("1/2", &["ask"]),
        ("3'270", &["ask"]),
        ("3.270,50", &["ask"]),
        ("1,50,0", &["ask"]),
        ("03,270", &["ask"]),
        ("09170000000", &["ask"]),
        ("999999999999999", &["ask"]),
        ("$50", &["ask"]),
        ("50 dollars", &["ask"]),
        ("50 centavos", &["ask"]),
        ("1.5m", &["ask"]),
        ("n95", &["ask"]),
        ("3\u{200B}270", &["3270"]),
        ("\u{202E}3270", &["ask"]),
        ("٣٢٧٠", &["ask"]),
        ("½", &["ask"]),
        ("5²", &["ask"]),
        ("3\u{336}2\u{336}", &["ask"]),
        ("may 18", &["ask"]),
        ("Utang ni Jun 20", &["20"]),
        ("Jun 20", &["ask"]),
        ("Jan. 18", &["ask"]),
        ("18 June", &["ask"]),
        // One is mostly an article.
        ("isa pa", &["weak 1"]),
        ("one more", &["weak 1"]),
        ("one peso", &["1"]),
    ]);
}

#[test]
fn counts_times_dates_are_not_money() {
    assert_read(&[
        ("8:30", &["time"]),
        ("8:30pm", &["time"]),
        ("8 pm", &["time"]),
        ("8pm", &["time"]),
        ("alas 8", &["time"]),
        ("alas-8", &["time"]),
        ("alas otso", &["time"]),
        ("8 ng gabi", &["ask"]),
        ("2027-01-18", &["date"]),
        ("1/18/2027", &["date"]),
        ("1/18", &["date"]),
        ("January 18", &["date"]),
        ("Feb. 18", &["date"]),
        ("18 Enero", &["date"]),
        ("ika-18", &["ask"]),
        ("18th", &["ask"]),
        ("3%", &["percent"]),
        ("3 %", &["percent"]),
        ("10 percent", &["percent"]),
        ("20 sasakyan", &["count"]),
        ("may 20 sasakyan", &["ask"]),
        ("tatlong washer", &["count"]),
        ("apat na washer", &["count"]),
        ("5 kilo", &["count"]),
        ("5kg", &["count"]),
        ("1.5 kilo", &["count"]),
        ("1/2 kilo", &["count"]),
        ("Bumili ng 3 kilo, 90", &["ask", "90"]),
        ("isang sako", &["count"]),
        ("Sweldo 1,200 sa 3 washers", &["1200", "ask"]),
        ("Sweldo 1,200 sa 3 na washer", &["1200", "ask"]),
        // What could also be an amount is asked and never left out.
        ("GCash 50 washer 300", &["ask", "300"]),
        ("Palengke, 90 washer 300", &["ask", "300"]),
        ("Kaha 2,250 sasakyan 20", &["ask", "20"]),
        ("Palengke, 1,500 helper 500", &["ask", "500"]),
        ("isang libo't isang sasakyan", &["ask"]),
        ("nobenta tatlong washer", &["ask"]),
        ("2,250 kilo", &["ask"]),
        ("25:70", &["ask"]),
        ("January 500", &["500"]),
        ("may 500", &["500"]),
    ]);
}

#[test]
fn a_money_mark_makes_it_money() {
    assert_read(&[
        ("Baboy ₱300 kilo", &["300"]),
        ("Paid ₱50 helper", &["50"]),
        ("P50 helper", &["50"]),
        ("Php 20 sasakyan", &["20"]),
        ("₱8 pm", &["8"]),
        ("₱18 Enero", &["18"]),
        ("Enero 18 pesos", &["18"]),
        ("50 pesos helper", &["50"]),
        ("limang piso", &["5"]),
        ("apat na piso", &["4"]),
        ("₱5kg", &["ask"]),
        ("₱8:30", &["ask"]),
        ("₱250/kilo", &["ask"]),
        // A word for money with no number beside it.
        ("limandanpung piso", &["ask"]),
        ("xyz pesos, yelo 90", &["ask", "90"]),
        ("daang piso", &["ask"]),
        ("₱ yelo", &["ask"]),
        ("singkwentapesos", &["ask"]),
        ("500₱", &["500"]),
        ("500 ₱", &["500"]),
        ("500Php", &["500"]),
        ("500php", &["500"]),
        ("500 PHP", &["500"]),
        ("Yelo 500 ₱, sabon 90₱", &["500", "90"]),
        ("500₱ yelo", &["500"]),
        ("20₱ sasakyan", &["20"]),
        ("Yelo 90 ₱250", &["90", "250"]),
        ("500₱-", &["ask"]),
        ("Php. 500", &["500"]),
        ("Php.500", &["500"]),
        ("PHP. 1,500", &["1500"]),
        ("P.500", &["500"]),
        ("P. 500", &["500"]),
        ("Yelo P.90, sabon 250", &["ask", "250"]),
    ]);
}

#[test]
fn the_word_before_says_what_the_first_of_two_numbers_is() {
    assert_read(&[
        ("alas 8 500 yelo", &["time", "ask"]),
        ("ika 8 500 yelo", &["ask", "ask"]),
        ("Enero 8 500 yelo", &["ask", "ask"]),
        ("Jan. 8 500 yelo", &["ask", "ask"]),
        ("#5 500", &["label", "500"]),
        ("no. 5 500", &["label", "500"]),
        ("table 5 500", &["label", "500"]),
        ("mesa 12 500", &["label", "500"]),
    ]);
}

#[test]
fn a_small_number_word_before_another_word_is_not_added() {
    assert_read(&[
        ("limang daan at dalawang galon ng tubig", &["ask"]),
        ("one thousand and two boxes of soap 90", &["ask", "90"]),
        ("isang libo at limang daan na yelo", &["ask"]),
        ("limang daan at dalawampu", &["520"]),
        ("limang daan at dalawampung piso", &["520"]),
        ("limang daan at dalawampu, yelo 90", &["520", "90"]),
    ]);
}

#[test]
fn a_count_is_sure_or_asked() {
    assert_read(&[
        ("1,500 palengke, 50 helper, 90 yelo", &["ask", "ask", "ask"]),
        ("50 helper, 1,500 palengke", &["ask", "ask"]),
        // A person or an order can name a cost, so only a linker makes a count.
        ("50 helper", &["ask"]),
        // A word after the thing makes another thing of it.
        ("90 motor oil", &["ask"]),
        ("90 car wash soap", &["ask"]),
        ("5 kilo ng baboy, 1,400", &["ask", "1400"]),
        ("Baboy, 5 kilo, 1,400", &["count", "1400"]),
        ("Yelo 90 and 50 helper", &["90", "ask"]),
        ("Yelo 90 at 50 helper", &["90", "ask"]),
        ("5 orders", &["ask"]),
        ("20 tao", &["ask"]),
        ("limang tao", &["count"]),
        ("3 na washer", &["count"]),
        ("1,500 palengke. 20 sasakyan", &["ask", "ask"]),
        ("₱1,500 palengke, 50 helper", &["ask", "ask"]),
        ("Palengke 500 Linggo.", &["ask"]),
        ("Yelo 90 kilo 3", &["ask", "ask"]),
        ("yelo 3 kilo 90", &["count", "90"]),
        ("Sweldo limandaan araw", &["ask"]),
        ("Sweldo 50 araw", &["ask"]),
        ("5 araw", &["ask"]),
        ("5 piraso", &["ask"]),
        ("tatlong araw", &["count"]),
        ("Sweldo tatlong araw", &["ask"]),
        ("Sweldo tatlong washer 1,200", &["count", "1200"]),
        ("GCash: 50 washer", &["ask"]),
        ("Helper - 50 washer", &["ask"]),
        ("- 20 sasakyan\n- 3 washer", &["ask", "ask"]),
        ("3 washers, 2 helpers, sweldo 1,200", &["ask", "ask", "1200"]),
        ("300 kilo", &["ask"]),
        ("kalahating kilo", &["count"]),
        ("Baboy 1/2 kilo, 150", &["ask", "150"]),
        ("isang softdrink 20", &["weak 1", "20"]),
        ("Kaha 2,250 at 20 sasakyan", &["2250", "ask"]),
    ]);
}

#[test]
fn a_count_in_digits_is_the_only_one_of_its_text() {
    assert_read(&[
        ("20 sasakyan. Kaha 4,200.", &["count", "4200"]),
        ("20 sasakyan lang po. Kaha 4,200.", &["count", "4200"]),
        ("Kaha 4,200. 20 sasakyan kahapon.", &["4200", "count"]),
        ("3 na washer. Kaha 4,200.", &["count", "4200"]),
        (
            "20 sasakyan. Sweldo ng tatlong washer 1,200.",
            &["count", "count", "1200"],
        ),
        ("₱500 helper, ₱300 washer, 90 motor", &["500", "300", "ask"]),
        ("₱1,500 helper, 90 motor", &["1500", "ask"]),
        ("500 pesos helper, 90 tray", &["500", "ask"]),
        ("500₱ helper, 90 tray", &["500", "ask"]),
        ("500 helper, 300 washer, 90 motor", &["ask", "ask", "ask"]),
        ("500 yelo. 90 motor", &["ask", "ask"]),
        ("- 500 yelo\n90 motor", &["ask", "ask"]),
        ("90 motor. 20 sasakyan", &["ask", "ask"]),
        ("90 motor. 3 kilo 250", &["ask", "ask", "250"]),
        // A sign or another word in the clause.
        ("(90 motor)", &["ask"]),
        ("90 motor / yelo", &["ask"]),
        ("\"90 motor\"", &["ask"]),
        // Not a count, so it waits for a blank.
        ("\"90\" motor", &["90"]),
        ("Yelo: 90 tray", &["ask"]),
        ("90 motor & yelo", &["ask"]),
        ("90 motor sa GCash", &["ask"]),
        ("GCash 20 kilo 90", &["ask", "90"]),
        ("Kaha 20 kilo 90", &["ask", "90"]),
        // The smaller number after "kilo" can be the count.
        ("Yelo 90 kilo 3", &["ask", "ask"]),
        // An amount for each takes only a count that is sure.
        ("50 helper, washers 400 each", &["ask", "ask"]),
        ("3 na washer, 400 each", &["count", "3 x 400 = 1200"]),
        ("3 kilo, 250/kilo", &["count", "3 x 250 = 750"]),
        ("3 kilo, yelo, 250/kilo", &["count", "ask"]),
        ("3 kilo. 250/kilo", &["count", "ask"]),
        ("3 kilo @ 250, 2 kilo @ 90", &["ask", "ask", "ask", "ask"]),
    ]);
}

#[test]
fn an_amount_for_each_is_asked_with_its_count() {
    assert_read(&[
        ("3 kilo @ 250", &["count", "3 x 250 = 750"]),
        ("3 pcs @ 50", &["count", "3 x 50 = 150"]),
        ("Yelo 3 pcs @ 50", &["count", "3 x 50 = 150"]),
        ("3 kilo x 250", &["count", "3 x 250 = 750"]),
        ("3 kilo * 250", &["count", "3 x 250 = 750"]),
        ("3pcs@50", &["count", "3 x 50 = 150"]),
        ("3 kilo 250/kilo", &["count", "3 x 250 = 750"]),
        ("5kg, 250/kilo", &["count", "5 x 250 = 1250"]),
        ("3 washers 400 each", &["count", "3 x 400 = 1200"]),
        ("3 washers 400 ea", &["count", "3 x 400 = 1200"]),
        ("tatlong washer tag-400", &["count", "3 x 400 = 1200"]),
        ("tatlong washer tagda 400", &["count", "3 x 400 = 1200"]),
        ("tag400", &["ask"]),
        ("tagdalawa 90", &["ask"]),
        ("tag-ulan yelo 90", &["90"]),
        ("3 washers, ₱400 each", &["ask", "ask"]),
        ("yelo @ 90", &["ask"]),
        ("250/kilo", &["ask"]),
        ("250 pesos/kilo", &["ask"]),
        ("400/washer", &["ask"]),
        ("500/araw", &["ask"]),
        ("400/each", &["ask"]),
        ("400 kada washer", &["ask"]),
        ("1.5 kilo @ 200", &["ask", "ask"]),
        ("3 kilo @ ₱250", &["count", "3 x 250 = 750"]),
        ("Yelo 3 pcs @ ₱50", &["count", "3 x 50 = 150"]),
        ("3 kilo @ 250/kilo", &["count", "3 x 250 = 750"]),
        ("3 kilo @ 250/balot", &["count", "ask"]),
        ("tatlong washer tig ₱400", &["count", "3 x 400 = 1200"]),
        ("3 washers, bawat isa ₱400", &["ask", "weak 1", "ask"]),
        ("3 washers, kada isa 400", &["ask", "weak 1", "ask"]),
        ("3 washers 400 per washer", &["count", "3 x 400 = 1200"]),
        ("bawat isa ₱400", &["weak 1", "ask"]),
        ("Tig-isa sila 500", &["weak 1", "ask"]),
        ("tiglilimang piso, tig-lilima 90", &["ask", "ask"]),
        ("Sweldo bawat isang helper sa umaga 400", &["weak 1", "ask"]),
        // No price is for a gram, and a price for another unit says nothing about this count.
        ("500g @ 250/kilo", &["count", "ask"]),
        ("5 balde, 250/kilo", &["count", "ask"]),
        // "Each" belongs to the number before it.
        ("400 each, sabon 250", &["ask", "250"]),
    ]);
}

#[test]
fn a_number_ends_after_a_glued_measure() {
    assert_read(&[
        ("Yelo 5kg 90", &["count", "90"]),
        ("Coke 1.5L 75", &["count", "75"]),
        ("90 5kg", &["90", "count"]),
        ("1.5kg", &["count"]),
        ("1/2kg", &["count"]),
        ("250ml", &["count"]),
        ("8:30 500", &["time", "500"]),
        ("2027-01-18 500", &["ask", "500"]),
        ("5piraso", &["ask"]),
    ]);
}

#[test]
fn times_and_dates_in_every_common_form() {
    assert_read(&[
        ("8 p.m.", &["time"]),
        ("8 a.m. yelo 90", &["time", "90"]),
        ("January 18, 2027", &["date", "date"]),
        ("January 18 2027", &["date", "date"]),
        ("January 18 2030 kaha", &["ask", "ask"]),
        ("January 18, 2027. Kaha 3,270", &["date", "date", "3270"]),
        ("18 January 2027", &["date", "date"]),
        ("June 18, 2027", &["date", "date"]),
        ("18 ng Enero", &["date"]),
        ("18 ng Enero, 2027", &["date", "date"]),
        ("18 ng Mayo", &["ask"]),
        ("Enero 18, 2,030 kaha", &["date", "2030"]),
        // A year that a word follows can be an amount.
        ("January 18, 2030 kaha", &["date", "ask"]),
        ("2027", &["2027"]),
        ("utang ni Jun 20, 90", &["20", "90"]),
    ]);
}

#[test]
fn a_money_word_always_has_a_number() {
    assert_read(&[
        ("limangraan pesos", &["ask"]),
        ("Yelo twenny pesos, sabon 250", &["ask", "250"]),
        ("Yelo twenny P", &["ask"]),
        ("Yelo ilang piso", &["ask"]),
        ("isang libo limangraan pesos", &["ask"]),
        ("disi pesos", &["ask"]),
        ("Yelo Php, sabon 250", &["ask", "250"]),
        ("Yelo ₱ daw", &["ask"]),
    ]);
}

#[test]
fn a_number_with_a_money_word_is_money() {
    assert_read(&[
        ("mesa 50 pesos 300 upuan", &["50", "ask"]),
        ("#50 pesos 300", &["ask", "300"]),
        ("Table 80 pesos 500 chair", &["80", "ask"]),
        ("table no. 5 pesos 300", &["5", "300"]),
        ("alas 8 pesos 500", &["8", "500"]),
        ("Enero 8 pesos 500", &["8", "500"]),
        ("20 pesos sasakyan", &["20"]),
        ("mesa 5 ₱300", &["label", "300"]),
        ("mesa 5 P 300", &["label", "300"]),
        ("mesa ₱50 300 upuan", &["ask"]),
        ("five grand pesos", &["5000"]),
        ("tig-isa pesos", &["ask"]),
    ]);
}

#[test]
fn a_part_of_a_number_word_is_never_left_out() {
    assert_read(&[
        ("disi otso", &["ask"]),
        ("disi grand", &["ask"]),
        ("ika2027 Feb.", &["ask"]),
        ("yelo disi otso", &["ask"]),
        ("dieci ocho", &["ask"]),
        ("labing walo", &["ask"]),
        ("six teen", &["ask"]),
        ("disi-otso", &["18"]),
        ("Yelo disi 90", &["90"]),
    ]);
}

#[test]
fn a_date_is_sure_only_in_a_whole_form() {
    assert_read(&[
        ("noong January 18", &["date"]),
        ("Petsa: January 18", &["ask"]),
        ("today is January 18, kaha 500", &["date", "500"]),
        ("ngayon ay ika-18 ng Enero", &["date"]),
        ("ika 18 ng Enero, 2027", &["date", "date"]),
        ("January 18th, 2027, kaha 500", &["date", "date", "500"]),
        ("on 1/18", &["date"]),
        ("Closed on 1/18", &["ask"]),
        ("Sabon 20/5", &["ask"]),
        ("Dec. 24. Kaha 500", &["date", "500"]),
        ("Kaha Dec. 24", &["ask"]),
        ("18 Dec. Kaha 500", &["date", "500"]),
        ("Mar. 18, 2027", &["date", "date"]),
        ("Jul. 18", &["date"]),
        ("Jun. 18, 2027", &["date", "date"]),
        ("Jun. 18", &["ask"]),
        ("Noong Hul. 18 ₱500", &["date", "500"]),
        ("3 set", &["ask"]),
        ("Septyembre 20", &["date"]),
        // A point after a whole month ends the sentence.
        ("Bayad ng July. 20 sasakyan", &["count"]),
        ("Sweldo ni August 20", &["20"]),
        ("Sweldo ni Mang August 20", &["20"]),
        ("August 20 sweldo", &["ask"]),
        ("August 20, sweldo 500", &["date", "500"]),
        ("Renta January 18 1,500", &["ask", "1500"]),
        ("Yelo 20 Enero", &["ask"]),
        ("18 January 500", &["ask", "500"]),
        // In the middle of a list it can be a person and an amount.
        ("Ben 40, August 20", &["40", "ask"]),
        ("Ben 40. August 20. Yelo 90", &["40", "ask", "90"]),
        ("Ben 40, 1/18", &["40", "ask"]),
        ("Ben 40, noong August 20", &["40", "date"]),
        ("Ben 40, August 20, 2027", &["40", "date", "date"]),
        ("Ben 40\nAugust 20, yelo 90", &["40", "date", "90"]),
    ]);
}

#[test]
fn a_money_mark_belongs_to_one_number() {
    assert_read(&[
        ("January 18 Php 500", &["date", "500"]),
        ("Alas 8 Php 500", &["time", "500"]),
        ("alas 8 ₱500 yelo", &["time", "ask"]),
        ("table 5 Php 500", &["label", "500"]),
        ("3 kilo ₱250", &["count", "250"]),
        ("3 kilo P 250", &["count", "250"]),
        ("P 150", &["150"]),
        ("P. 150", &["150"]),
        ("500P", &["500"]),
        ("500 P", &["500"]),
        ("500P 90", &["500", "90"]),
        ("500 P. Yelo 90", &["500", "90"]),
        ("20 P sasakyan", &["20"]),
        ("Yelo 90 pesos 250 sabon", &["90", "ask"]),
        ("one peso 50", &["1", "50"]),
        ("Yelo 90 pesos 3 kilo", &["90", "ask"]),
        ("8p.m. kaha 500", &["time", "500"]),
        ("₱8p.m.", &["8"]),
        ("8 p.m. P 90", &["time", "90"]),
        ("8 pm Php 90", &["time", "90"]),
    ]);
}

#[test]
fn a_tab_is_a_space_and_a_line_end_is_none() {
    assert_read(&[
        ("Yelo\t90\tsabon\t250", &["90", "250"]),
        ("3\tkilo\t250", &["count", "250"]),
        ("7\t80", &["ask"]),
        ("Php.\t500", &["500"]),
        ("yelo 7\r\n80 sabon", &["7", "ask"]),
    ]);
}

#[test]
fn number_words_with_a_linker_or_a_short_joint() {
    assert_read(&[
        ("sandaang piso", &["100"]),
        ("limandaang piso", &["500"]),
        ("siyam na raang piso", &["900"]),
        ("sandaang libo", &["100000"]),
        ("limang daang libo", &["500000"]),
        ("sandaa't limampu", &["150"]),
        ("isang daa't limampu", &["150"]),
        ("dalawang daa't pitumpu", &["270"]),
        ("limandaa’t dalawampu", &["520"]),
        ("trenta'y singko", &["35"]),
        ("dies mil", &["10000"]),
        ("siento singkwenta", &["150"]),
        ("beinte singko", &["25"]),
        ("mil sinkwenta", &["1050"]),
        ("otsosientos", &["800"]),
        ("dos sientos", &["200"]),
        ("five grand", &["5000"]),
        ("5 grand", &["5000"]),
        ("5 grand lang, yelo 90", &["5000", "90"]),
        // Only the last word of a part is a thousand.
        ("Grand total 5,000", &["ask"]),
        ("Sweldo 500 grand total 5,000", &["ask", "ask"]),
        ("otso tubig grand tubig", &["ask"]),
        ("fifties 3", &["ask"]),
        ("twenties", &["ask"]),
        ("five thousands", &["ask"]),
        ("hundreds", &["ask"]),
        ("2 billion", &["ask"]),
        ("twelve hundred", &["1200"]),
        ("ninety point fifty", &["ask"]),
        ("90 point 50", &["ask"]),
        ("twenty-twenty", &["ask"]),
    ]);
    for money in ["dolyar", "dollars", "euros", "yen", "pounds", "riyal", "dirham", "usd"] {
        assert_eq!(readings(&format!("50 {money}")), ["ask"], "{money}");
        assert_eq!(readings(&format!("limampung {money}")), ["ask"], "{money}");
    }
    assert_eq!(readings("usd 50, €50, 50€"), ["ask", "ask", "ask"]);
}

#[test]
fn a_spelling_that_no_list_knows_never_changes_an_amount() {
    assert_read(&[
        ("isang libo limangraan", &["ask"]),
        ("dalawang libo tatlunggdaan limampu", &["ask"]),
        ("tatlong libo dalawang gaan at pitumpu", &["ask"]),
        ("limangraan at limampu", &["ask"]),
        ("one thousand fiive-hundred", &["ask"]),
        ("two thousnad fifty", &["ask"]),
        ("twenty-fve", &["ask"]),
        ("sandaaan't limampu", &["ask"]),
        ("limandaa't-xyz", &["ask"]),
        // A name between two amounts is no part of a number.
        ("Palengke isang libo sweldo limandaan", &["1000", "500"]),
        ("benta tatlong libo renta limandaan", &["3000", "500"]),
        ("yelo limangraan", &["ask"]),
        ("Kaha 3,270, palengke limanglibo", &["3270", "5000"]),
        ("sampunglibo", &["10000"]),
        ("dalawanglibo't limandaan", &["2500"]),
        ("twothousand", &["2000"]),
        // The limit: alone and without a word for money it is a word.
        ("yelo singkuwentta", &[]),
        ("Nakaraan", &[]),
        // A word that is near a number joins no digits, and right after them a scale is asked.
        ("Kuryente 500 kwarto 300", &["500", "300"]),
        ("Sabon 250 shampu 120", &["250", "120"]),
        ("Renta isang libo kwarto 300", &["1000", "300"]),
        ("Nakaraang dalawang araw, yelo 90", &["ask", "90"]),
        ("Sabon 250 thousnad 120", &["ask", "120"]),
        ("isa-isa", &[]),
    ]);
}

#[test]
fn a_word_that_is_nearly_a_scale_is_asked() {
    assert_read(&[
        ("Yelo 3 tousand", &["ask"]),
        ("Yelo 3 hunderd", &["ask"]),
        ("Yelo tatlong libu", &["ask"]),
        ("isang libu", &["ask"]),
        ("Yelo 3 hunderd sabon 250", &["ask", "250"]),
        ("Yelo ₱3 tousand", &["ask"]),
        ("Yelo 3 kilo 250", &["count", "250"]),
        ("Bread 60 milk 90", &["60", "90"]),
        ("Kape 60 oil 90", &["60", "90"]),
        ("Kape 60 mix 90", &["60", "90"]),
        ("Kape 60 libro 90", &["60", "90"]),
    ]);
}

#[test]
fn a_scale_or_a_half_never_stands_loose_after_a_number() {
    assert_read(&[
        ("Kaha 4 na raan, yelo 90", &["400", "90"]),
        ("5 na daan", &["500"]),
        ("₱4 na raan", &["400"]),
        ("4 na libo", &["4000"]),
        ("anim na raan", &["600"]),
        ("anim po na raan", &["ask"]),
        ("isang buong daan", &["ask"]),
        ("Kaha 2 and a half thousand, yelo 90", &["ask", "90"]),
        ("3 at kalahating libo", &["ask"]),
        ("Yelo 90 pesos at kalahati", &["ask"]),
        ("Kaha 2 & a half", &["ask"]),
        ("Yelo 90pesos at kalahati", &["ask", "ask"]),
        ("1/20 pesos libo", &["ask", "ask"]),
        ("Kaha 2 thou gcash 900", &["ask", "900"]),
        ("Kaha 3 tawsan yelo 90", &["ask", "90"]),
        ("Kaha 3 tausan yelo 90", &["ask", "90"]),
        ("Kaha 2 milion yelo 90", &["ask", "90"]),
        ("Kaha 4 na libu yelo 90", &["ask", "90"]),
        ("Yelo 90 at sabon 250", &["90", "250"]),
        ("Yelo 90, kalahating kilo", &["90", "count"]),
    ]);
}

#[test]
fn a_spanish_style_number_word_has_a_linker_too() {
    assert_read(&[
        ("Yelo 90, kinseng pamasahe", &["90", "ask"]),
        ("benteng piso", &["20"]),
        ("singkwentang piso", &["50"]),
        ("kinseng washer", &["count"]),
    ]);
}

#[test]
fn only_a_known_word_leaves_the_number_before_it() {
    assert_read(&[
        ("Yelo 50 cts", &["ask"]),
        ("Yelo 50 sentabo", &["ask"]),
        ("Yelo 50 sentabong", &["ask"]),
        ("Yelo 50 centabos", &["ask"]),
        ("Yelo 90 bawas 10", &["ask", "ask"]),
        ("Yelo 90 tawad", &["ask"]),
        ("Sweldo 400 ea", &["ask"]),
        ("500 yelo", &["ask"]),
        ("Yelo 90 kahapon", &["90"]),
        ("Yelo 90 lang po, sabon 250", &["90", "250"]),
        ("Yelo 90 galing sa bahay", &["90"]),
        ("Yelo 90 pesos tubig", &["90"]),
        ("Yelo 150 Tess", &["150"]),
        ("500 yelo sabon 90", &["500", "90"]),
        ("dalawang tubig", &["ask"]),
        ("Yelo limang daang sabon 90", &["ask", "90"]),
    ]);
}

#[test]
fn a_space_after_the_comma_of_thousands_is_asked() {
    assert_read(&[
        ("1, 500", &["1500 or 1 and 500"]),
        ("12, 500", &["12500 or 12 and 500"]),
        ("₱1, 500", &["1500 or 1 and 500"]),
        ("P1, 500", &["1500 or 1 and 500"]),
        ("Kaha 12, 500.50, yelo 90", &["12500.5 or 12 and 500.5", "90"]),
        ("1, 200, 300", &["1", "200", "300"]),
        ("Yelo 90, 500, 300 kaha", &["90", "500", "300"]),
        ("Php 100, 200, 300", &["100", "200", "300"]),
        ("Yelo 90, 100, 120, 80", &["90", "100", "120", "80"]),
        ("₱100, ₱200, 300", &["100", "200", "300"]),
        ("100, 200 pesos, 300 pesos", &["100", "200", "300"]),
        ("GCash 780, 870 pala", &["780870 or 780 and 870"]),
        ("Yelo 90, 25", &["90", "25"]),
        ("1,200, 150", &["1200", "150"]),
        ("January 18, 500", &["date", "500"]),
        ("Dec. 24 500", &["ask", "500"]),
        ("Dec. 24 ₱500", &["date", "500"]),
        ("Dec. 24, 500", &["date", "500"]),
    ]);
}

#[test]
fn a_year_and_a_range_of_days() {
    assert_read(&[
        ("August 2027", &["ask"]),
        ("noong Agosto 2026", &["ask"]),
        ("ngayong Agosto 2027 kaha 500", &["ask", "500"]),
        ("Enero 2050", &["ask"]),
        ("18 January 2050", &["ask", "ask"]),
        ("August 18 to 20", &["date", "date"]),
        ("August 18 hanggang 20, kaha 500", &["date", "date", "500"]),
        ("August 18-20", &["date"]),
        ("Noong August 18-20 ₱500", &["date", "500"]),
        ("August 18 to 20, 2027", &["date", "date", "date"]),
        ("August 18-20, 2027", &["date", "date"]),
        ("Sarado August 18 to 20 kaha 500", &["ask", "ask", "500"]),
        ("Jun 18 to 20", &["ask", "ask"]),
        ("August 18 - 20", &["ask", "ask"]),
    ]);
}

#[test]
fn an_hour_with_its_minutes_is_a_time() {
    for hour in ["8.30", "8:30"] {
        for part in [
            "am", "pm", "a.m.", "p.m.", "umaga", "hapon", "gabi", "tanghali", "ng umaga", "ng hapon", "ng gabi",
            "noon", "nn",
        ] {
            let text = format!("{hour} {part}");
            // With a point and only a part of the day it can be a price.
            let is_sure = hour.contains(':') || part.ends_with(['m', '.']);
            assert_eq!(readings(&text), [if is_sure { "time" } else { "ask" }], "{text}");
        }
        assert_eq!(readings(&format!("alas {hour}")), ["time"]);
    }
    assert_read(&[
        ("alas-8.30", &["time"]),
        ("8.30pm", &["time"]),
        ("Closed 8.30 ng gabi kaha 500", &["ask", "500"]),
        ("Closed 8:30 ng gabi kaha 500", &["time", "500"]),
        ("Pamasahe 13.50 umaga, 13.50 gabi, kaha 500", &["ask", "ask", "500"]),
        ("Yelo 8.30", &["8.3"]),
        ("Alas otso 500", &["time", "500"]),
        ("Alas dose ₱500", &["time", "500"]),
        ("alas otso singkwenta", &["850 or 8.5"]),
        ("₱8.30 pm", &["8.3"]),
        ("90.50 ng gabi", &["ask"]),
    ]);
}

#[test]
fn a_number_of_a_name_a_label_or_a_list() {
    let mut lists = lists();
    lists.places.extend(["GCash 2".to_string(), "Branch 2".to_string()]);
    for text in ["GCash 2 500", "Padala sa Branch 2", "Branch 2, yelo 90"] {
        let cut = words::cut_with(text, &lists);
        let number = cut.numbers().next().expect("a number");
        assert_eq!(
            (number.shown(), &number.reading),
            ("2", &Reading::Ask(Ask::Amount)),
            "{text}"
        );
        assert_every_typing(text, &lists, &answer("day.close", &json!([])));
    }
    let cut = words::cut_with("GCash ₱2", &lists);
    let number = cut.numbers().next().expect("a number");
    assert!(matches!(number.reading, Reading::One(_)));
    assert_read(&[
        ("table 5, 500", &["ask", "500"]),
        ("table no. 5, 500", &["ask", "500"]),
        ("mesa 5: ₱500", &["ask", "500"]),
        ("room 5 - 500", &["ask", "500"]),
        ("#5, 500", &["ask", "500"]),
        ("kwarto 5 500", &["label", "500"]),
        ("1. Yelo 90\n2. Sabon 250", &["label", "90", "label", "250"]),
        ("1) Yelo 90\n2) Sabon 250", &["label", "90", "label", "250"]),
        ("1) 20 sasakyan", &["ask", "count"]),
        ("1. 500", &["ask", "500"]),
        ("1) ₱500", &["ask", "500"]),
        ("1. Mali", &["ask"]),
        ("90.", &["90"]),
    ]);
}

#[test]
fn a_container_is_counted() {
    assert_read(&[
        ("Yelo 3 bags @ 50", &["count", "3 x 50 = 150"]),
        ("3 galon", &["count"]),
        ("Tubig 3 bote 90", &["ask", "ask"]),
        ("Bigas 2 sako 90", &["ask", "ask"]),
        ("Yelo 50 gallon 300", &["ask", "ask"]),
        ("Yelo 50 box 200, kaha 500", &["ask", "ask", "500"]),
        ("Ulam 80 tray 120", &["ask", "ask"]),
        ("Yelo 3 box 90 each", &["count", "3 x 90 = 270"]),
        ("Bigas, 2 sako, 2,400", &["count", "2400"]),
        ("Yelo 2 kilong 90", &["count", "90"]),
        ("Yelo 3 box 90", &["ask", "ask"]),
        ("Yelo 3 box at home 90", &["ask", "90"]),
    ]);
}

#[test]
fn same_amount_in_two_places_is_two_numbers() {
    assert_read(&[
        ("500 and 500", &["500", "500"]),
        ("500, 500", &["500500 or 500 and 500"]),
        ("yelo 90 at sweldo 500", &["90", "500"]),
        ("limandaan, limandaan", &["500", "500"]),
    ]);
}

#[test]
fn very_long_or_odd_text_is_safe() {
    let parts = [
        "ñ",
        "₱",
        "1",
        "1 ",
        "1,",
        "a",
        "isang ",
        "isa't",
        "'t",
        "tig-",
        "-",
        "x1",
        "3x",
        "\u{200B}",
        "\u{3164}",
        "1\u{200B}",
        "\u{202E}",
        "👩‍🍳",
        "3\u{FE0F}\u{20E3}",
        "\u{301}",
        "．",
        "９",
        "٣",
        "½",
        "\n",
        "libo ",
        "mali 1 ",
        "at ",
        "k",
        ".5",
        "İ",
        "ß1",
    ];
    for part in parts {
        let text: String = part.chars().cycle().take(4_000).collect();
        assert_whole(&text, &cut(&text));
        assert_eq!(app::words::numbers::cut(&(text + "a"), &lists()), Err(TooLong));
    }
    assert!(cut("").pieces.is_empty());
    let peña = cut("Utang ni Pen\u{303}a 90");
    assert_eq!(peña.words().last().expect("a word").shown(), "Pen\u{303}a");
    assert_eq!(peña.numbers().count(), 1);
}

/// The worst texts at the limit. The bound is generous, because a machine can be busy with other work.
#[test]
fn the_longest_text_is_read_in_time() {
    for (start, part) in [
        ("", "₱"),
        ("500 ", "po "),
        ("", "p"),
        ("", "p "),
        ("", "na "),
        ("3", " ₱"),
        ("", "1 "),
        ("", "isang "),
        ("", "isang libo at limang daan "),
        ("", "USD "),
        ("", ","),
        ("", "3 kilo "),
        ("", "January 3 "),
        ("bawat ", "po "),
        ("3 kilo ", "@ "),
        ("", "a."),
        ("", "at "),
        ("", "1,"),
        ("", "a-"),
    ] {
        let text: String = start.chars().chain(part.chars().cycle()).take(4_000).collect();
        let begin = Instant::now();
        cut(&text);
        let time = begin.elapsed();
        assert!(time < Duration::from_secs(5), "{part:?}: {time:?}");
        assert_eq!(app::words::numbers::cut(&(text + "a"), &lists()), Err(TooLong));
    }
}

/// Text that looks like an evening: numbers, number words and signs in any order.
fn nearly_an_evening() -> impl Strategy<Value = String> {
    let piece = prop_oneof![
        "[0-9]{1,5}",
        "[0-9]{1,3},[0-9]{2,3}",
        "[ .,:;/₱Pkx'%+\n-]",
        prop::sample::select(vec![
            " isang ",
            " libo ",
            "'t ",
            " daan ",
            " at ",
            " na ",
            " tig-",
            " kalahati ",
            " seven ",
            " eighty ",
            " washer ",
            " kilo ",
            " each ",
            " may ",
            " mali ",
            " pala ",
            " ñ ",
            " pm ",
            "\u{200B}",
            "\u{202E}",
            "３",
        ])
        .prop_map(String::from),
    ];
    proptest::collection::vec(piece, 0..40).prop_map(|pieces| pieces.concat())
}

proptest! {
    #[test]
    fn every_digit_is_in_exactly_one_piece(
        any_text in proptest::collection::vec(any::<char>(), 0..96).prop_map(|chars| chars.into_iter().collect::<String>()),
        evening in nearly_an_evening(),
    ) {
        for text in [any_text, evening] {
            let pieces = cut(&text);
            assert_whole(&text, &pieces);
            let digits = text.chars().filter(|sign| sign.is_numeric()).count();
            let in_numbers: usize = pieces
                .numbers()
                .map(|number| number.shown().chars().filter(|sign| sign.is_numeric()).count())
                .sum();
            prop_assert_eq!(in_numbers, digits);
        }
    }

    /// No word of a list ends with this letter.
    #[test]
    fn a_strange_word_at_the_end_of_a_clause_is_asked(
        label in prop::sample::select(vec!["", "yelo ", "sweldo ni Ben "]),
        number in prop::sample::select(vec!["3", "₱90", "1,500", "90.50", "3.2k", "tatlong", "limandaan", "three hundred"]),
        small in prop::sample::select(vec!["", " lang", " po na"]),
        word in "[b-df-hj-np-tv-z]{1,8}q",
        end in prop::sample::select(vec!["", ".", ", sabon 250", "\n", "; mesa"]),
    ) {
        let text = format!("{label}{number}{small} {word}{end}");
        prop_assert_eq!(&readings(&text)[0], "ask", "{}", text);
    }

    #[test]
    fn a_piece_holds_no_more_than_one_choice_of_two_amounts(
        amounts in proptest::collection::vec(
            (
                prop::sample::select(vec!["", "", "", "yelo ", "kaha "]),
                prop::sample::select(vec!["", "", "", "₱", "Php "]),
                prop::sample::select(vec!["1", "80", "90", "100", "120", "300", "500", "500.50", "1,200", "limandaan"]),
                prop::sample::select(vec!["", "", "", " pesos"]),
            ),
            2..6,
        ),
    ) {
        let text: Vec<String> = amounts.iter().map(|(label, mark, amount, after)| format!("{label}{mark}{amount}{after}")).collect();
        let text = text.join(", ");
        let cut = cut(&text);
        let places = cut.numbers().map(|number| match number.reading {
            Reading::Apart { .. } => 2,
            Reading::One(_) | Reading::Choose(_) | Reading::Ask(_) | Reading::NotMoney(_) | Reading::Weak(_) => 1,
        });
        prop_assert!(places.sum::<usize>() >= amounts.len(), "{}", text);
        prop_assert!(cut.numbers().all(|number| number.shown().matches(", ").count() < 2), "{}", text);
    }

    #[test]
    fn a_small_number_before_a_scale_or_a_half_is_never_read_alone(
        label in prop::sample::select(vec!["", "kaha ", "sweldo ni Ben ", "₱"]),
        (number, small) in prop::sample::select(vec![
            ("2", "2"), ("4", "4"), ("12", "12"), ("1.5", "1.5"), ("isang", "1"), ("apat", "4"), ("anim", "6"),
            ("tatlong", "3"), ("kinseng", "15"), ("two", "2"),
        ]),
        between in proptest::collection::vec(
            prop::sample::select(vec!["na", "po", "at", "and", "a", "lang", "ng", "buong", "pesos"]),
            0..3,
        ),
        scale in prop::sample::select(vec![
            "daan", "raan", "daang", "libo", "libong", "thousand", "hundred", "mil", "milyon", "million", "kalahati",
            "kalahating", "half", "libu", "tousand", "hunderd", "thou", "tawsan", "tausan", "milion", "millon",
        ]),
        after in prop::sample::select(vec![
            "", ".", ", yelo 90", " yelo 90", " 90", " ₱90", " at 90", " pesos", " sa kaha", " Tess", " libo", "\n90",
        ]),
    ) {
        let between: String = between.iter().map(|word| format!(" {word}")).collect();
        let text = format!("{label}{number}{between} {scale}{after}");
        let first = &readings(&text)[0];
        prop_assert!(first != small && *first != format!("weak {small}"), "{} {}", text, first);
    }

    #[test]
    fn a_written_amount_is_read_as_it_is(pesos in 1_000_i64..1_000_000, centavos in 0_i64..100) {
        let grouped = format!("{},{:03}.{centavos:02}", pesos / 1_000, pesos % 1_000);
        let plain = format!("{pesos}.{centavos:02}");
        for text in [&grouped, &plain] {
            prop_assert_eq!(readings(text), vec![amount(&plain).normalized().to_string()]);
        }
    }
}
