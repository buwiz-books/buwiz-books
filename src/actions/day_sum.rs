//! The sum of an evening, and the parts of it for the journal. Pure code: it knows places by the name of their role, and
//! no account numbers.

use laravel::numeric::Decimal;

pub const DRAWER: &str = "drawer";
pub const BOX_AT_HOME: &str = "box_at_home";

/// From this gap on the person is asked before anything is saved.
pub const GAP_TO_ASK: i64 = 100;

/// What a person says about an evening. A place is `DRAWER`, `BOX_AT_HOME` or any other name, and a person is any name.
#[derive(Debug, Clone, Default)]
pub struct Evening {
    pub drawer: Option<Drawer>,
    /// The costs that this drawer paid earlier that day. They have their entries already.
    pub saved_earlier: Decimal,
    pub paid_out: Vec<PaidOut>,
    /// What the owner took out of the drawer.
    pub i_took: Decimal,
    /// The numbers that were said for places without a drawer, such as GCash.
    pub said: Vec<Said>,
    /// Sales that were paid into a place without a number of its own.
    pub paid_into: Vec<Said>,
    pub not_paid: Vec<NotPaid>,
    pub old_debts: Vec<OldDebt>,
    pub other_in: Vec<OtherIn>,
    /// The total from a second source, such as a sheet.
    pub said_total: Option<Decimal>,
}

#[derive(Debug, Clone)]
pub struct Drawer {
    pub morning: Decimal,
    pub now: Decimal,
    /// What stays for tomorrow. The rest goes to the box at home. Empty: nothing goes there.
    pub stays: Option<Decimal>,
}

#[derive(Debug, Clone)]
pub struct PaidOut {
    pub from: String,
    pub amount: Decimal,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Said {
    pub place: String,
    pub amount: Decimal,
}

#[derive(Debug, Clone)]
pub struct NotPaid {
    pub person: String,
    pub amount: Decimal,
}

#[derive(Debug, Clone)]
pub struct OldDebt {
    pub person: String,
    pub place: String,
    pub amount: Decimal,
}

#[derive(Debug, Clone)]
pub struct OtherIn {
    pub why: MoneyIn,
    pub place: String,
    pub amount: Decimal,
}

/// Money that came in and is no sale.
#[derive(Debug, Clone, PartialEq)]
pub enum MoneyIn {
    OwnerPut,
    Deposit { person: String },
    Borrowed { person: String },
}

/// What a line of the journal stands for.
#[derive(Debug, Clone, PartialEq)]
pub enum Role {
    Place(String),
    /// What this person owes.
    Owes(String),
    Sales,
    /// The cost at this position in `paid_out`.
    Cost(usize),
    OwnerTook,
    OwnerPut,
    Deposit(String),
    Borrowed(String),
    /// The drawer is short with a debit, and over with a credit.
    Gap,
}

/// A debit is above zero, and a credit is below.
#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    pub role: Role,
    pub amount: Decimal,
}

/// One entry of the evening.
#[derive(Debug, Clone, PartialEq)]
pub struct Part {
    pub name: &'static str,
    pub lines: Vec<Line>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Sum {
    /// What was sold for money, place by place. The drawer comes first.
    pub sold_at: Vec<Said>,
    /// Sold by the money and by what is not paid yet.
    pub from_the_money: Decimal,
    /// Sold for the books: the second number when there is one.
    pub sold: Decimal,
    /// The second number less the money. Above zero the money is short.
    pub gap: Option<Decimal>,
    /// What the drawer would hold without the gap.
    pub should_be: Option<Decimal>,
    pub parts: Vec<Part>,
}

/// Numbers that can not all be right. They are a question, and never an entry.
#[derive(Debug, Clone, PartialEq)]
pub enum CanNotBe {
    /// The sales of this place are below zero.
    BelowZero { place: String, sales: Decimal },
    /// More stays for tomorrow than what is in the drawer.
    StaysMoreThanCounted { now: Decimal, stays: Decimal },
}

impl Sum {
    /// Whether the gap needs an answer before Save (BP-15).
    pub fn asks_about_the_gap(&self) -> bool {
        self.gap
            .as_ref()
            .is_some_and(|gap| gap.abs() >= Decimal::from(GAP_TO_ASK))
    }
}

impl Evening {
    pub fn sum(&self) -> Result<Sum, CanNotBe> {
        let sold_at = self.sold_at()?;
        let not_paid: Decimal = self.not_paid.iter().map(|sale| &sale.amount).sum();
        let from_the_money = sold_at.iter().map(|sold| &sold.amount).sum::<Decimal>() + not_paid + self.paid_into();
        let gap = self.said_total.as_ref().map(|said| said - &from_the_money);
        let sold = self.said_total.clone().unwrap_or_else(|| from_the_money.clone());
        let should_be = match (&self.drawer, &gap) {
            (Some(drawer), Some(gap)) => Some(&drawer.now + gap),
            (None, _) | (_, None) => None,
        };
        let parts = [
            ("sales", self.sales_lines(&sold_at, &sold, gap.as_ref())),
            ("paid_into", self.paid_into_lines()),
            ("costs", self.costs_lines()),
            (
                "owner",
                moved(Role::OwnerTook, Role::Place(DRAWER.into()), &self.i_took),
            ),
            ("old_debts", self.old_debts_lines()),
            ("other_in", self.other_in_lines()),
            ("to_box", self.to_box_lines()?),
        ];
        let parts = parts
            .into_iter()
            .map(|(name, mut lines)| {
                lines.retain(|line| !line.amount.is_zero());
                Part { name, lines }
            })
            .filter(|part| !part.lines.is_empty())
            .collect();
        Ok(Sum {
            sold_at,
            from_the_money,
            sold,
            gap,
            should_be,
            parts,
        })
    }

    /// Old debts and other money that came into this place, which are no sales.
    fn no_sale_into(&self, place: &str) -> Decimal {
        let old_debts = self.old_debts.iter().filter(|paid| paid.place == place);
        let other_in = self.other_in.iter().filter(|money| money.place == place);
        old_debts
            .map(|paid| &paid.amount)
            .chain(other_in.map(|money| &money.amount))
            .sum()
    }

    fn paid_into(&self) -> Decimal {
        self.paid_into.iter().map(|paid| &paid.amount).sum()
    }

    /// Decided: a place has a number of its own when it is the drawer or a number was said for it, and only from such a
    /// number money that is no sale is taken off. The price is that money into another place is nothing but its entry.
    fn sold_at(&self) -> Result<Vec<Said>, CanNotBe> {
        let drawer = self.drawer.iter().map(|drawer| {
            let from_the_drawer = self.paid_out.iter().filter(|paid| paid.from == DRAWER);
            let paid_out =
                from_the_drawer.map(|paid| &paid.amount).sum::<Decimal>() + &self.saved_earlier + &self.i_took;
            let amount = &drawer.now - &drawer.morning + paid_out - self.no_sale_into(DRAWER);
            Said {
                place: DRAWER.into(),
                amount,
            }
        });
        let others = self.said.iter().map(|said| Said {
            place: said.place.clone(),
            amount: &said.amount - self.no_sale_into(&said.place),
        });
        let sold_at: Vec<Said> = drawer.chain(others).collect();
        match sold_at.iter().find(|sold| sold.amount < Decimal::from(0)) {
            Some(below) => Err(CanNotBe::BelowZero {
                place: below.place.clone(),
                sales: below.amount.clone(),
            }),
            None => Ok(sold_at),
        }
    }

    fn sales_lines(&self, sold_at: &[Said], sold: &Decimal, gap: Option<&Decimal>) -> Vec<Line> {
        let places = sold_at
            .iter()
            .map(|sold| debit(Role::Place(sold.place.clone()), &sold.amount));
        let not_paid = self
            .not_paid
            .iter()
            .map(|sale| debit(Role::Owes(sale.person.clone()), &sale.amount));
        let gap = gap.map(|gap| debit(Role::Gap, gap));
        places
            .chain(not_paid)
            .chain(gap)
            .chain([credit(Role::Sales, &(sold - self.paid_into()))])
            .collect()
    }

    fn paid_into_lines(&self) -> Vec<Line> {
        self.paid_into
            .iter()
            .flat_map(|paid| moved(Role::Place(paid.place.clone()), Role::Sales, &paid.amount))
            .collect()
    }

    fn costs_lines(&self) -> Vec<Line> {
        let costs = self
            .paid_out
            .iter()
            .enumerate()
            .map(|(position, paid)| debit(Role::Cost(position), &paid.amount));
        let places = self
            .paid_out
            .iter()
            .map(|paid| credit(Role::Place(paid.from.clone()), &paid.amount));
        costs.chain(places).collect()
    }

    fn old_debts_lines(&self) -> Vec<Line> {
        self.old_debts
            .iter()
            .flat_map(|paid| {
                let (place, person) = (paid.place.clone(), paid.person.clone());
                moved(Role::Place(place), Role::Owes(person), &paid.amount)
            })
            .collect()
    }

    fn other_in_lines(&self) -> Vec<Line> {
        self.other_in
            .iter()
            .flat_map(|money| {
                let from = match &money.why {
                    MoneyIn::OwnerPut => Role::OwnerPut,
                    MoneyIn::Deposit { person } => Role::Deposit(person.clone()),
                    MoneyIn::Borrowed { person } => Role::Borrowed(person.clone()),
                };
                moved(Role::Place(money.place.clone()), from, &money.amount)
            })
            .collect()
    }

    fn to_box_lines(&self) -> Result<Vec<Line>, CanNotBe> {
        let Some(Drawer {
            now,
            stays: Some(stays),
            ..
        }) = &self.drawer
        else {
            return Ok(Vec::new());
        };
        if stays > now {
            return Err(CanNotBe::StaysMoreThanCounted {
                now: now.clone(),
                stays: stays.clone(),
            });
        }
        let (into, from) = (Role::Place(BOX_AT_HOME.into()), Role::Place(DRAWER.into()));
        Ok(moved(into, from, &(now - stays)))
    }
}

fn debit(role: Role, amount: &Decimal) -> Line {
    Line {
        role,
        amount: amount.clone(),
    }
}

fn credit(role: Role, amount: &Decimal) -> Line {
    Line { role, amount: -amount }
}

fn moved(into: Role, from: Role, amount: &Decimal) -> Vec<Line> {
    vec![debit(into, amount), credit(from, amount)]
}
