//! Who and what a sentence names, by the table in docs/plans/blueprint/steps/step-1.md.

use app::words::names::{Found, Names, Place, PlaceSort};

const DODONG: u32 = 1;
const TESS: u32 = 2;
const ALING_NENE: u32 = 3;
const PENA: u32 = 4;
const PENA_WITH_TILDE: u32 = 5;
const ANA: u32 = 6;
const ANA_MARIA: u32 = 7;
const BEN_ONE: u32 = 8;
const BEN_TWO: u32 = 9;
const DRAWER: u32 = 101;
const BOX: u32 = 102;
const GCASH: u32 = 103;
const BPI: u32 = 104;
const CARD: u32 = 105;

fn names() -> Names<u32> {
    let people = [
        (DODONG, "Dodong"),
        (TESS, "Tess"),
        (ALING_NENE, "Aling Nene"),
        (PENA, "Pena"),
        (PENA_WITH_TILDE, "Peña"),
        (ANA, "Ana"),
        (ANA_MARIA, "Ana Maria"),
        (BEN_ONE, "Ben"),
        (BEN_TWO, "ben"),
    ];
    let places = [
        (DRAWER, "Drawer of The Carinderia", PlaceSort::Drawer),
        (BOX, "Box at home", PlaceSort::Box),
        (GCASH, "GCash", PlaceSort::Wallet),
        (BPI, "BPI Savings", PlaceSort::Bank),
        (CARD, "Visa", PlaceSort::Card),
    ];
    Names {
        people: people.map(|(id, name)| (id, name.to_owned())).into(),
        places: places
            .map(|(id, name, sort)| Place {
                id,
                name: name.to_owned(),
                sort,
            })
            .into(),
        costs: ["Market", "light bill", "light"].map(String::from).into(),
    }
}

/// A name in the words of the sentence, and the IDs that it fits.
type Named<'a> = (&'a str, &'a [u32]);

/// Each name is in the sentence, fits somebody, and is a line of the short lists once.
fn find(sentence: &str) -> Found<u32> {
    let found = names().find(sentence);
    let lists = found.lists();
    assert!(lists.accounts.is_empty());
    assert_eq!(lists.people.len(), found.people.len());
    assert_eq!(lists.places.len(), found.places.len());
    for (at, person) in found.people.iter().enumerate() {
        assert!(sentence.contains(&person.words), "{sentence}: {person:?}");
        assert!(!person.ids.is_empty());
        assert_eq!(found.person(&person.words), person.ids);
        assert!(found.people[at + 1..].iter().all(|other| other.ids != person.ids));
    }
    for place in &found.places {
        assert!(!place.ids.is_empty());
        assert_eq!(found.place(&place.words), place.ids);
    }
    found
}

#[test]
fn a_sentence_names_people_by_all_the_words_of_their_name() {
    let table: &[(&str, &[Named])] = &[
        (
            "Dodong owes 260. Tess paid 150.",
            &[("Dodong", &[DODONG]), ("Tess", &[TESS])],
        ),
        ("DODONG owes 260", &[("DODONG", &[DODONG])]),
        ("Utang ni Dodong, 260. Dodong paid 100", &[("Dodong", &[DODONG])]),
        // A title can be more or less.
        ("Nagbayad si Nene ng 95", &[("Nene", &[ALING_NENE])]),
        ("Nagbayad si Aling Nene ng 95", &[("Aling Nene", &[ALING_NENE])]),
        ("Kuya Dodong owes 260", &[("Kuya Dodong", &[DODONG])]),
        ("Aling owes 260", &[]),
        // The ñ counts, in both ways to type it.
        ("Peña owes 20", &[("Peña", &[PENA_WITH_TILDE])]),
        ("Pen\u{303}a owes 20", &[("Pen\u{303}a", &[PENA_WITH_TILDE])]),
        ("Pena owes 20", &[("Pena", &[PENA])]),
        // The longer name counts.
        ("Ana Maria owes 20", &[("Ana Maria", &[ANA_MARIA])]),
        ("Ana owes 20, Maria 30", &[("Ana", &[ANA])]),
        ("GCash from Ana. Maria owes 20", &[("Ana", &[ANA])]),
        // Two people with one name: both, and nobody guesses.
        ("Ben owes 20", &[("Ben", &[BEN_ONE, BEN_TWO])]),
        // No part of a word, and no name that is nearly the same.
        ("Dodongs owes 20", &[]),
        ("Dodon owes 20", &[]),
        ("Baby owes 120", &[]),
        ("", &[]),
    ];
    for (sentence, people) in table {
        let found = find(sentence);
        let named: Vec<Named> = found
            .people
            .iter()
            .map(|one| (one.words.as_str(), one.ids.as_slice()))
            .collect();
        assert_eq!(named, *people, "{sentence}");
    }
}

#[test]
fn a_sentence_names_places_by_their_name_or_by_a_word_for_their_sort() {
    let table: &[(&str, &[Named])] = &[
        ("Laman ng kaha 3,270", &[("drawer", &[DRAWER])]),
        ("Drawer 3,270, ice 90 cash", &[("drawer", &[DRAWER])]),
        ("Palengke 1,500 galing sa bahay", &[("box_at_home", &[BOX])]),
        ("Market 1,500 from the box at home", &[("box_at_home", &[BOX])]),
        ("Gcash 780", &[("Gcash", &[GCASH])]),
        ("G-Cash 780, GCash 20", &[("G-Cash", &[GCASH])]),
        ("Tubig 520 galing sa bangko", &[("bangko", &[BPI])]),
        ("Water 520 from BPI Savings", &[("BPI Savings", &[BPI])]),
        ("Soap 250, card", &[("card", &[CARD])]),
        ("Maya 200", &[]),
        ("Market 1,500", &[]),
    ];
    for (sentence, places) in table {
        let found = find(sentence);
        let named: Vec<Named> = found
            .places
            .iter()
            .map(|one| (one.words.as_str(), one.ids.as_slice()))
            .collect();
        assert_eq!(named, *places, "{sentence}");
    }
    let mut two_wallets = names();
    two_wallets.places.push(Place {
        id: 106,
        name: "GCash of Jen".into(),
        sort: PlaceSort::Wallet,
    });
    assert_eq!(two_wallets.find("gcash of jen 20").place("gcash of jen"), [106]);
    assert_eq!(two_wallets.find("GCash 780").place("GCash"), [GCASH]);
    two_wallets.places[2].name = "GCash of Tess".into();
    assert_eq!(two_wallets.find("GCash 780").place("GCash"), [GCASH, 106]);
}

#[test]
fn a_sentence_names_the_costs_that_the_business_knows() {
    assert_eq!(
        find("market 1,500, light bill 800, ice 90").costs,
        ["market", "light bill"]
    );
    assert_eq!(find("The light 800").costs, ["light"]);
}

/// A name that the answer calls new is looked up by the same rule.
#[test]
fn a_new_name_is_nobody_of_the_business() {
    for (name, ids) in [
        ("Baby", &[][..]),
        ("dodong", &[DODONG]),
        ("Nene", &[ALING_NENE]),
        ("Ben", &[BEN_ONE, BEN_TWO]),
    ] {
        assert_eq!(names().person(name), ids, "{name}");
    }
}
