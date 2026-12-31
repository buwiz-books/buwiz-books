//! The sum of an evening, without a database.

use app::actions::day_sum::{
    BOX_AT_HOME, CanNotBe, DRAWER, Drawer, Evening, MoneyIn, NotPaid, OldDebt, OtherIn, PaidOut, Role, Said, Sum,
};
use laravel::numeric::Decimal;

const GCASH: &str = "gcash";
const BANK: &str = "bank";

fn pesos(amount: i64) -> Decimal {
    Decimal::from(amount)
}

fn drawer(morning: i64, now: i64) -> Option<Drawer> {
    Some(Drawer {
        morning: pesos(morning),
        now: pesos(now),
        stays: None,
    })
}

fn paid_out(costs: &[(&str, i64)]) -> Vec<PaidOut> {
    let paid = costs.iter().map(|(from, amount)| PaidOut {
        from: from.to_string(),
        amount: pesos(*amount),
    });
    paid.collect()
}

fn said(place: &str, amount: i64) -> Vec<Said> {
    vec![Said {
        place: place.into(),
        amount: pesos(amount),
    }]
}

fn not_paid(person: &str, amount: i64) -> Vec<NotPaid> {
    vec![NotPaid {
        person: person.into(),
        amount: pesos(amount),
    }]
}

fn old_debt(person: &str, place: &str, amount: i64) -> Vec<OldDebt> {
    vec![OldDebt {
        person: person.into(),
        place: place.into(),
        amount: pesos(amount),
    }]
}

/// Market 1,500, helper 500 and ice 90 from the drawer, and Jen took 300.
fn jens_evening() -> Evening {
    Evening {
        drawer: drawer(2_700, 3_270),
        paid_out: paid_out(&[(DRAWER, 1_500), (DRAWER, 500), (DRAWER, 90)]),
        i_took: pesos(300),
        said: said(GCASH, 780),
        not_paid: not_paid("Dodong", 260),
        old_debts: old_debt("Tess", DRAWER, 150),
        ..Evening::default()
    }
}

fn the_evening_of_the_carwash() -> Evening {
    Evening {
        drawer: drawer(1_000, 2_250),
        paid_out: paid_out(&[(DRAWER, 1_200), (DRAWER, 250)]),
        i_took: pesos(500),
        said: said(GCASH, 950),
        not_paid: not_paid("Ben", 200),
        old_debts: old_debt("Mila", DRAWER, 150),
        ..Evening::default()
    }
}

fn the_evening_of_the_software() -> Evening {
    Evening {
        said: said(GCASH, 5_000),
        ..Evening::default()
    }
}

/// 4,910 in cash and 610 by GCash, and the sheet says `said_total`.
fn january_16_of_the_carwash(cash: i64, said_total: i64) -> Evening {
    Evening {
        drawer: drawer(1_000, 1_000 + cash),
        said: said(GCASH, 610),
        said_total: Some(pesos(said_total)),
        ..Evening::default()
    }
}

/// The lines of a part, those of one role added up.
fn lines(sum: &Sum, name: &str) -> Vec<(Role, i64)> {
    let part = sum.parts.iter().find(|part| part.name == name).expect("this part");
    let mut added: Vec<(Role, i64)> = Vec::new();
    for line in &part.lines {
        let amount = line.amount.to_i64().expect("whole pesos");
        match added.iter_mut().find(|(role, _)| *role == line.role) {
            Some((_, sum)) => *sum += amount,
            None => added.push((line.role.clone(), amount)),
        }
    }
    added
}

fn names(sum: &Sum) -> Vec<&'static str> {
    sum.parts.iter().map(|part| part.name).collect()
}

fn place(name: &str) -> Role {
    Role::Place(name.into())
}

fn owes(person: &str) -> Role {
    Role::Owes(person.into())
}

#[test]
fn jens_evening_sold_3850() {
    let sum = jens_evening().sum().expect("a sum");
    assert_eq!(sum.sold, pesos(3_850));
    assert_eq!(sum.sold_at, [said(DRAWER, 2_810), said(GCASH, 780)].concat());
    // Without a second number the app never says that the drawer is right.
    assert_eq!((sum.gap, sum.should_be), (None, None));
}

#[test]
fn jens_evening_makes_four_entries() {
    let sum = jens_evening().sum().expect("a sum");
    assert_eq!(names(&sum), ["sales", "costs", "owner", "old_debts"]);
    let sales = [
        (place(DRAWER), 2_810),
        (place(GCASH), 780),
        (owes("Dodong"), 260),
        (Role::Sales, -3_850),
    ];
    assert_eq!(lines(&sum, "sales"), sales);
    let costs = [
        (Role::Cost(0), 1_500),
        (Role::Cost(1), 500),
        (Role::Cost(2), 90),
        (place(DRAWER), -2_090),
    ];
    assert_eq!(lines(&sum, "costs"), costs);
    assert_eq!(lines(&sum, "owner"), [(Role::OwnerTook, 300), (place(DRAWER), -300)]);
    assert_eq!(lines(&sum, "old_debts"), [(place(DRAWER), 150), (owes("Tess"), -150)]);
}

#[test]
fn money_for_the_box_is_a_fifth_entry() {
    let mut evening = jens_evening();
    evening.drawer.as_mut().expect("a drawer").stays = Some(pesos(2_700));
    let sum = evening.sum().expect("a sum");
    assert_eq!(names(&sum), ["sales", "costs", "owner", "old_debts", "to_box"]);
    assert_eq!(
        lines(&sum, "to_box"),
        [(place(BOX_AT_HOME), 570), (place(DRAWER), -570)]
    );
    assert_eq!(sum.sold, pesos(3_850));

    evening.drawer.as_mut().expect("a drawer").stays = Some(pesos(3_271));
    let more_than_counted = CanNotBe::StaysMoreThanCounted {
        now: pesos(3_270),
        stays: pesos(3_271),
    };
    assert_eq!(evening.sum(), Err(more_than_counted));
}

#[test]
fn the_carwash_sold_4200() {
    let sum = the_evening_of_the_carwash().sum().expect("a sum");
    assert_eq!(sum.sold, pesos(4_200));
    let sales = [
        (place(DRAWER), 3_050),
        (place(GCASH), 950),
        (owes("Ben"), 200),
        (Role::Sales, -4_200),
    ];
    assert_eq!(lines(&sum, "sales"), sales);
}

#[test]
fn software_sold_5000_without_a_drawer() {
    let sum = the_evening_of_the_software().sum().expect("a sum");
    assert_eq!(sum.sold, pesos(5_000));
    assert_eq!(names(&sum), ["sales"]);
    assert_eq!(lines(&sum, "sales"), [(place(GCASH), 5_000), (Role::Sales, -5_000)]);
}

#[test]
fn an_old_debt_paid_into_the_bank_is_no_sale() {
    let mut evening = Evening {
        old_debts: old_debt("Green Gate School", BANK, 29_400),
        ..the_evening_of_the_software()
    };
    let sum = evening.sum().expect("a sum");
    assert_eq!(sum.sold, pesos(5_000));
    let paid = [(place(BANK), 29_400), (owes("Green Gate School"), -29_400)];
    assert_eq!(lines(&sum, "old_debts"), paid);

    // A bank with a number of its own has the old debt in that number.
    evening.said.extend(said(BANK, 30_000));
    assert_eq!(evening.sum().expect("a sum").sold, pesos(5_600));
}

#[test]
fn a_sale_paid_into_a_place_without_a_number_counts_in_full() {
    // Ana pays what she owed, and Ben owed nothing.
    for ben in [500, 100] {
        let mut evening = Evening {
            old_debts: old_debt("Ana", BANK, 300),
            paid_into: said(BANK, ben),
            ..the_evening_of_the_software()
        };
        let sum = evening.sum().expect("a sum");
        assert_eq!(sum.sold, pesos(5_000 + ben));
        assert_eq!(sum.sold_at, said(GCASH, 5_000));
        assert_eq!(names(&sum), ["sales", "paid_into", "old_debts"]);
        assert_eq!(lines(&sum, "sales"), [(place(GCASH), 5_000), (Role::Sales, -5_000)]);
        assert_eq!(lines(&sum, "paid_into"), [(place(BANK), ben), (Role::Sales, -ben)]);
        assert_eq!(lines(&sum, "old_debts"), [(place(BANK), 300), (owes("Ana"), -300)]);

        // It is a part of the money that a sheet is compared with.
        evening.said_total = Some(pesos(5_000 + ben + 40));
        let sum = evening.sum().expect("a sum");
        assert_eq!((sum.sold, sum.gap), (pesos(5_040 + ben), Some(pesos(40))));
        let sales = sum.parts.iter().flat_map(|part| &part.lines);
        let sales = sales.filter(|line| line.role == Role::Sales).map(|line| &line.amount);
        assert_eq!(sales.sum::<Decimal>(), pesos(-5_040 - ben));
    }
}

#[test]
fn a_cost_paid_from_the_box_is_not_added_back() {
    let evening = Evening {
        drawer: drawer(2_700, 4_770),
        paid_out: paid_out(&[(BOX_AT_HOME, 1_500), (DRAWER, 500), (DRAWER, 90)]),
        ..jens_evening()
    };
    let sum = evening.sum().expect("a sum");
    assert_eq!(sum.sold, pesos(3_850));
    let from = lines(&sum, "costs").split_off(3);
    assert_eq!(from, [(place(BOX_AT_HOME), -1_500), (place(DRAWER), -590)]);
}

#[test]
fn ice_written_in_the_morning_counts_once() {
    let same = Evening {
        saved_earlier: pesos(90),
        paid_out: paid_out(&[(DRAWER, 1_500), (DRAWER, 500)]),
        ..jens_evening()
    };
    let sum = same.sum().expect("a sum");
    assert_eq!(sum.sold, pesos(3_850));
    assert_eq!(lines(&sum, "costs").pop(), Some((place(DRAWER), -2_000)));

    let second = Evening {
        saved_earlier: pesos(90),
        ..jens_evening()
    };
    assert_eq!(second.sum().expect("a sum").sold, pesos(3_940));
}

#[test]
fn a_gap_is_shown_and_sales_stay() {
    let sum = january_16_of_the_carwash(4_910, 5_570).sum().expect("a sum");
    assert_eq!(sum.from_the_money, pesos(5_520));
    assert_eq!((sum.gap.clone(), sum.asks_about_the_gap()), (Some(pesos(50)), false));
    assert_eq!(sum.should_be, Some(pesos(5_960)));
    let short = [
        (place(DRAWER), 4_910),
        (place(GCASH), 610),
        (Role::Gap, 50),
        (Role::Sales, -5_570),
    ];
    assert_eq!(lines(&sum, "sales"), short);

    let over = january_16_of_the_carwash(4_910, 5_500).sum().expect("a sum");
    assert!(lines(&over, "sales").contains(&(Role::Gap, -20)));
    assert!(lines(&over, "sales").contains(&(Role::Sales, -5_500)));

    let it_fits = january_16_of_the_carwash(4_910, 5_520).sum().expect("a sum");
    assert_eq!(it_fits.gap, Some(pesos(0)));
    assert_eq!(lines(&it_fits, "sales").len(), 3);
}

#[test]
fn a_gap_of_100_asks_first() {
    let sum = january_16_of_the_carwash(4_860, 5_570).sum().expect("a sum");
    assert_eq!(sum.from_the_money, pesos(5_470));
    let short = [
        (place(DRAWER), 4_860),
        (place(GCASH), 610),
        (Role::Gap, 100),
        (Role::Sales, -5_570),
    ];
    assert_eq!(lines(&sum, "sales"), short);
    for (said_total, asks) in [(5_570, true), (5_569, false), (5_371, false), (5_370, true)] {
        let sum = january_16_of_the_carwash(4_860, said_total).sum().expect("a sum");
        assert_eq!(sum.asks_about_the_gap(), asks, "{said_total}");
    }
}

#[test]
fn a_drawer_that_can_not_be_is_a_question() {
    let evening = Evening {
        drawer: drawer(2_700, 100),
        ..Evening::default()
    };
    let below = CanNotBe::BelowZero {
        place: DRAWER.into(),
        sales: pesos(-2_600),
    };
    assert_eq!(evening.sum(), Err(below));

    let more_debts_than_money = Evening {
        old_debts: old_debt("Tess", GCASH, 800),
        ..jens_evening()
    };
    let below = CanNotBe::BelowZero {
        place: GCASH.into(),
        sales: pesos(-20),
    };
    assert_eq!(more_debts_than_money.sum(), Err(below));
}

#[test]
fn every_entry_balances_and_places_agree() {
    let person = || "Lorna".to_string();
    let other_in = [
        MoneyIn::OwnerPut,
        MoneyIn::Deposit { person: person() },
        MoneyIn::Borrowed { person: person() },
    ];
    let mut evenings = vec![
        jens_evening(),
        the_evening_of_the_carwash(),
        the_evening_of_the_software(),
        january_16_of_the_carwash(4_910, 5_570),
        january_16_of_the_carwash(4_860, 5_300),
        Evening::default(),
    ];
    for (why, at) in other_in.into_iter().zip([DRAWER, GCASH, BANK]) {
        evenings.push(Evening {
            saved_earlier: pesos(90),
            other_in: vec![OtherIn {
                why,
                place: at.into(),
                amount: pesos(500),
            }],
            ..jens_evening()
        });
    }
    let with_a_box = evenings.clone().into_iter().filter_map(|mut evening| {
        evening.drawer.as_mut()?.stays = Some(pesos(700));
        Some(evening)
    });
    let with_a_box: Vec<Evening> = with_a_box.collect();
    for evening in evenings.iter().chain(&with_a_box) {
        let sum = evening.sum().expect("a sum");
        for part in &sum.parts {
            let sides: Decimal = part.lines.iter().map(|line| &line.amount).sum();
            assert!(sides.is_zero(), "{evening:?} {part:?}");
        }
        let into = |name: &str| -> Decimal {
            let lines = sum.parts.iter().flat_map(|part| &part.lines);
            lines
                .filter(|line| line.role == place(name))
                .map(|line| &line.amount)
                .sum()
        };
        if let Some(drawer) = &evening.drawer {
            let ends_with = drawer.stays.as_ref().unwrap_or(&drawer.now);
            assert_eq!(
                &drawer.morning - &evening.saved_earlier + into(DRAWER),
                *ends_with,
                "{evening:?}"
            );
        }
        for said in &evening.said {
            assert_eq!(into(&said.place), said.amount, "{evening:?}");
        }
        let sold_at: Decimal = sum.sold_at.iter().map(|sold| &sold.amount).sum();
        assert!(sum.sold_at.iter().all(|sold| sold.amount >= pesos(0)));
        let not_paid: Decimal = evening.not_paid.iter().map(|sale| &sale.amount).sum();
        assert_eq!(sold_at + not_paid + sum.gap.clone().unwrap_or_default(), sum.sold);
    }
}
