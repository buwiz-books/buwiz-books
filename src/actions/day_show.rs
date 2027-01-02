//! One day of a shop in simple numbers. It only reads.

use std::collections::{BTreeMap, BTreeSet};

use laravel::db;
use laravel::db::DatabaseError;
use laravel::numeric::Decimal;
use laravel::str::Uuid;
use laravel::time::civil::Date;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::cost_words::CostAccount;
use super::day_close::{DayClose, DebtLine, MoneyInLine, NotPaidLine, PaidLine, WhyIn, sales_account};
use super::evening::{self, Person};
use super::kinds::{Blanks, Who};
use super::receipts::Receipt;
use super::shop_save::open_shop;
use crate::models::{Account, Shop, ShopDay};

pub(super) const IS_CHANGING: &str = "Someone is changing this day. Load it again.";

/// A person or a place. A person who is not saved yet has no ID.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(super) struct Named {
    pub id: Option<Uuid>,
    pub name: String,
}

#[derive(Debug, PartialEq, Serialize)]
pub(super) struct PaidNumber {
    /// The ID that `day.fix` takes for this line. A new line has none.
    pub line: Option<Uuid>,
    pub what: String,
    pub amount: Decimal,
    pub person: Option<Named>,
    pub place: Named,
    /// It has a receipt of its own, from before the closing.
    pub was_saved_before: bool,
}

#[derive(Debug, PartialEq, Serialize)]
pub(super) struct PlaceNumber {
    pub place: Named,
    pub amount: Decimal,
}

#[derive(Debug, PartialEq, Serialize)]
pub(super) struct Numbered {
    pub line: Option<Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<&'static str>,
    pub person: Option<Named>,
    pub amount: Decimal,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub place: Option<Named>,
}

/// A saved day, or the day as a fix would save it.
#[derive(Debug, PartialEq, Serialize)]
pub(super) struct DayNumbers {
    pub sold: Decimal,
    pub paid_out: Decimal,
    pub i_took: Decimal,
    pub drawer_now: Option<Decimal>,
    pub stays_for_tomorrow: Option<Decimal>,
    pub to_box: Option<Decimal>,
    pub said_total: Option<Decimal>,
    pub gap: Option<Decimal>,
    pub gap_answer: Option<String>,
    pub costs: Vec<PaidNumber>,
    pub wallet_in: Vec<PlaceNumber>,
    /// Sales that were paid into a place without a number of its own.
    pub paid_into: Vec<PlaceNumber>,
    pub not_paid: Vec<Numbered>,
    pub old_debts_paid: Vec<Numbered>,
    pub money_in_no_sale: Vec<Numbered>,
}

impl DayNumbers {
    /// Fills in the two sums that are worked out from the other numbers.
    pub fn with_sums(mut self) -> Self {
        self.paid_out = self.costs.iter().map(|cost| &cost.amount).sum::<Decimal>().normalized();
        self.to_box = match (&self.drawer_now, &self.stays_for_tomorrow) {
            (Some(now), Some(stays)) => Some((now - stays).normalized()),
            (None, _) | (_, None) => None,
        };
        self
    }
}

/// A cost with a receipt of its own that the drawer paid before the closing.
#[derive(Clone)]
pub(super) struct EarlierCost {
    pub id: Uuid,
    pub what: String,
    pub amount: Decimal,
    pub person: Option<Person>,
    pub account: CostAccount,
    pub rev: i32,
}

/// A debt from before that the day wrote down.
#[derive(Clone, db::FromRow)]
pub(super) struct SavedDebt {
    pub id: Uuid,
    pub person_id: Uuid,
    pub person: String,
    pub amount: Decimal,
    pub day: Date,
    pub rev: i32,
}

#[derive(db::FromRow)]
struct CostRow {
    id: Uuid,
    shop_day_id: Option<Uuid>,
    what: String,
    amount: Decimal,
    person_id: Option<Uuid>,
    rev: i32,
    account_id: Uuid,
    account_number: String,
    account: String,
    place_id: Uuid,
}

/// One of the two accounts of a debt from before, by the entry of its own row.
#[derive(db::FromRow)]
struct DebtAccount {
    person_id: Uuid,
    /// What the person owes, and not the capital of the owner against it.
    is_owed: bool,
    id: Uuid,
    account_number: String,
    name: String,
}

/// Every kind of row that a saved day can hold.
///
/// Decided: the first numbers of a shop are no rows of a day, because they have a receipt of their own and a fix can not
/// change them. The price is that a place which only they name has to be active.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RowKind {
    /// A cost of the closing.
    Cost,
    /// A cost with a receipt of its own that the drawer paid before the closing.
    EarlierCost,
    NotPaid,
    OldDebtPaid,
    OwnerPut,
    Deposit,
    Borrowed,
    OwnerTook,
    /// The sales, with the places that they were paid into.
    Sale,
    /// What went from the drawer to the box.
    Moved,
    Gap,
    DebtFromBefore,
    /// A morning that was typed, as the first number of the drawer.
    TypedMorning,
}

impl RowKind {
    pub fn all() -> impl Iterator<Item = Self> {
        std::iter::successors(Some(Self::Cost), |kind| match kind {
            Self::Cost => Some(Self::EarlierCost),
            Self::EarlierCost => Some(Self::NotPaid),
            Self::NotPaid => Some(Self::OldDebtPaid),
            Self::OldDebtPaid => Some(Self::OwnerPut),
            Self::OwnerPut => Some(Self::Deposit),
            Self::Deposit => Some(Self::Borrowed),
            Self::Borrowed => Some(Self::OwnerTook),
            Self::OwnerTook => Some(Self::Sale),
            Self::Sale => Some(Self::Moved),
            Self::Moved => Some(Self::Gap),
            Self::Gap => Some(Self::DebtFromBefore),
            Self::DebtFromBefore => Some(Self::TypedMorning),
            Self::TypedMorning => None,
        })
    }
}

/// The people, places and accounts that the rows of a saved day have. All of them stay valid for a fix of that day.
#[derive(Default)]
pub(super) struct Held {
    pub people: BTreeSet<Uuid>,
    pub places: BTreeSet<Uuid>,
    pub accounts: Vec<Uuid>,
}

impl Held {
    fn add(&mut self, person: Option<Uuid>, place: Option<Uuid>, account: Option<&CostAccount>) {
        self.people.extend(person);
        self.places.extend(place);
        self.accounts.extend(account.map(|account| account.id));
    }
}

struct PlaceOfMoney {
    name: String,
    account_id: Uuid,
}

/// A saved day as its rows have it now.
pub(super) struct SavedEvening {
    pub row: ShopDay,
    pub receipt: Receipt,
    /// The shop with the drawer and the box that it had on that day.
    pub shop: Shop,
    /// The lines as if they were typed again.
    pub told: DayClose,
    pub earlier: Vec<EarlierCost>,
    /// Sales that were paid into a place without a number of its own.
    pub paid_into: Vec<(Uuid, Decimal)>,
    pub first_number: Option<Decimal>,
    pub debts: Vec<SavedDebt>,
    pub total_id: Uuid,
    /// Everybody in this business, also who is not active any more.
    pub people: Vec<(Uuid, String)>,
    sold: Decimal,
    income_account_id: Uuid,
    income_category: Option<String>,
    vat_class: Option<String>,
    places: BTreeMap<Uuid, PlaceOfMoney>,
    /// The drawer that the shop uses now, also when the day did not count it.
    pub drawer_now: Option<Uuid>,
    /// The box that took the rest of the drawer.
    moved_to: Option<Uuid>,
    /// The account of each row that does not hold it itself.
    accounts: BTreeMap<Uuid, CostAccount>,
    accounts_of_debts: Vec<(Uuid, bool, CostAccount)>,
    start_row: Option<Uuid>,
    took_row: Option<Uuid>,
}

/// Reads until the row is the same before and after, at most three times, so that everything is of one version.
///
/// Decided: it reads again and does not open a snapshot, because the door has read the role of the member by then, and a
/// transaction takes its snapshot with its first read. The price is a second read of the row.
async fn in_one_version<Row, Shown, RowNow, Reading>(
    row_now: impl Fn() -> RowNow,
    read: impl Fn(Row) -> Reading,
) -> laravel::Result<Shown>
where
    Row: Clone + PartialEq,
    RowNow: Future<Output = laravel::Result<Row>>,
    Reading: Future<Output = laravel::Result<Shown>>,
{
    for _ in 0..3 {
        let row = row_now().await?;
        let shown = read(row.clone()).await;
        // The transaction is over after an error of the database.
        if shown.as_ref().is_err_and(|error| error.is::<DatabaseError>()) || row_now().await? == row {
            return shown;
        }
    }
    Err(laravel::Error::msg(IS_CHANGING))
}

impl SavedEvening {
    /// The day as it is saved now, all of one version. Nothing when it is not saved.
    pub async fn now(workspace_id: Uuid, shop_id: Uuid, day: Date) -> laravel::Result<Option<Self>> {
        in_one_version(
            move || evening::saved_day(workspace_id, shop_id, day),
            move |row| async move {
                match row {
                    Some(row) => Self::of(workspace_id, row).await.map(Some),
                    None => Ok(None),
                }
            },
        )
        .await
    }

    async fn of(workspace_id: Uuid, row: ShopDay) -> laravel::Result<Self> {
        let receipt = evening::receipt_of(workspace_id, &row)
            .await?
            .ok_or_else(|| laravel::Error::msg("The row of this day is gone"))?;
        let (day_id, day) = (row.id, row.day);
        let (total_id, sold, income_account_id, income_category, vat_class) = db::query!(
            "SELECT id, total, income_account_id, income_category, vat_class FROM sales
             WHERE workspace_id = {workspace_id} AND shop_day_id = {day_id} AND kind = 'day_total'
               AND state = 'counted'"
        )
        .select_one_as::<(Uuid, Decimal, Uuid, Option<String>, Option<String>)>()
        .await?
        .ok_or_else(|| laravel::Error::msg("The row of this day is gone"))?;
        let people: Vec<(Uuid, String)> =
            db::query!("SELECT id, name FROM parties WHERE workspace_id = {workspace_id}")
                .select_as()
                .await?;
        let places: Vec<(Uuid, String, Uuid)> =
            db::query!("SELECT id, name, account_id FROM financial_accounts WHERE workspace_id = {workspace_id}")
                .select_as()
                .await?;
        let places = places
            .into_iter()
            .map(|(id, name, account_id)| (id, PlaceOfMoney { name, account_id }));
        let money: Vec<(Uuid, String, String, Decimal, Uuid, Option<Uuid>)> = db::query!(
            "SELECT id, why, direction, amount, place_id, person_id FROM money_lines
             WHERE workspace_id = {workspace_id} AND shop_day_id = {day_id} AND state = 'counted'
             ORDER BY amount DESC, id"
        )
        .select_as()
        .await?;
        let not_paid: Vec<(Uuid, Uuid, Decimal)> = db::query!(
            "SELECT id, person_id, total FROM sales
             WHERE workspace_id = {workspace_id} AND shop_day_id = {day_id} AND kind = 'unpaid' AND state = 'counted'
             ORDER BY total DESC, id"
        )
        .select_as()
        .await?;
        let debts: Vec<SavedDebt> = db::query!(
            "SELECT s.id, s.person_id, p.name AS person, s.total AS amount, s.day, s.rev FROM sales s
             JOIN parties p ON p.workspace_id = s.workspace_id AND p.id = s.person_id
             WHERE s.workspace_id = {workspace_id} AND s.shop_day_id = {day_id} AND s.kind = 'old_debt'
               AND s.state = 'counted'
             ORDER BY s.id"
        )
        .select_as()
        .await?;

        let mut shop = open_shop(workspace_id, row.shop_id).await?;
        let drawer_now = shop.drawer_place_id;
        shop.drawer_place_id = match &row.counted_amount {
            Some(_) => own_drawer(workspace_id, shop.id).await?,
            None => None,
        };
        let moved_to = money
            .iter()
            .find(|(_, why, direction, ..)| why == "moved" && direction == "in")
            .map(|(.., place_id, _)| *place_id);
        shop.box_place_id = moved_to.or(shop.box_place_id);

        let wallet_in = said_for_places(&receipt)?;
        let accounts = accounts_of_rows(workspace_id, &receipt).await?;
        let of_why = |wanted: &'static str| money.iter().filter(move |(_, why, ..)| why == wanted);
        let has_its_own_number = |place_id: &Uuid| {
            shop.drawer_place_id == Some(*place_id) || wallet_in.iter().any(|(said, _)| said == place_id)
        };
        let paid_into = of_why("sale")
            .filter(|(.., place_id, _)| !has_its_own_number(place_id))
            .map(|(_, _, _, amount, place_id, _)| (*place_id, amount.clone()))
            .collect();
        let old_debts_paid = of_why("old_debt")
            .filter_map(|(id, _, _, amount, place_id, person_id)| {
                Some(DebtLine {
                    line: Some(*id),
                    person: Who::Known((*person_id)?),
                    amount: amount.clone(),
                    place: Some(*place_id),
                    account: accounts.get(id).cloned(),
                })
            })
            .collect();
        let money_in_no_sale = money
            .iter()
            .filter_map(|(id, why, _, amount, place_id, person_id)| {
                Some(MoneyInLine {
                    line: Some(*id),
                    why: WhyIn::of(why, person_id.map(Who::Known))?,
                    amount: amount.clone(),
                    place: Some(*place_id),
                    account: accounts.get(id).cloned(),
                })
            })
            .collect();
        let i_took: Decimal = of_why("owner_took").map(|(_, _, _, amount, ..)| amount).sum();
        let [start_row, took_row] = ["start", "owner_took"].map(|why| of_why(why).map(|(id, ..)| *id).next());
        let first_number = of_why("start").map(|(_, _, _, amount, ..)| amount.clone()).next();

        let (mut paid_out, mut earlier) = (Vec::new(), Vec::new());
        for cost in costs_of(workspace_id, shop.id, day).await? {
            let account = CostAccount {
                id: cost.account_id,
                account_number: cost.account_number,
                name: cost.account,
            };
            if cost.shop_day_id == Some(day_id) {
                paid_out.push(PaidLine {
                    line: Some(cost.id),
                    what: cost.what,
                    amount: cost.amount,
                    person: cost.person_id.map(Who::Known),
                    from: Some(cost.place_id),
                    account: Some(account),
                });
            } else if shop.drawer_place_id == Some(cost.place_id) {
                let name = people.iter().find(|(id, _)| Some(*id) == cost.person_id);
                earlier.push(EarlierCost {
                    id: cost.id,
                    what: cost.what,
                    amount: cost.amount,
                    person: name.map(|(id, name)| Person {
                        id: *id,
                        name: name.clone(),
                        is_new: false,
                    }),
                    account,
                    rev: cost.rev,
                });
            }
        }
        let debt_accounts: Vec<DebtAccount> = db::query!(
            "SELECT s.person_id, l.party_id IS NOT NULL AS is_owed, a.id, a.account_number, a.name
             FROM sales s
             JOIN entry_sources source
                 ON source.workspace_id = s.workspace_id AND source.record_type = 'sale' AND source.record_id = s.id
                 AND NOT source.takes_back
             JOIN journal_headers h ON h.workspace_id = source.workspace_id AND h.id = source.journal_id
             JOIN journal_lines l ON l.workspace_id = h.workspace_id AND l.journal_header_id = h.id
             JOIN accounts a ON a.workspace_id = l.workspace_id AND a.id = l.account_id
             WHERE s.workspace_id = {workspace_id} AND s.shop_day_id = {day_id} AND s.kind = 'old_debt'
               AND s.state = 'counted' AND h.reversed_by_journal_id IS NULL"
        )
        .select_as()
        .await?;
        let accounts_of_debts = debt_accounts.into_iter().map(|found| {
            let account = CostAccount {
                id: found.id,
                account_number: found.account_number,
                name: found.name,
            };
            (found.person_id, found.is_owed, account)
        });
        let accounts_of_debts = accounts_of_debts.collect();

        // When everything stays, what stays follows the count.
        let stays_for_tomorrow = row
            .stays_for_tomorrow
            .clone()
            .filter(|_| shop.box_place_id.is_some() && row.stays_for_tomorrow != row.counted_amount);
        let told = DayClose {
            shop_id: shop.id,
            day,
            drawer_start: None,
            drawer_now: row.counted_amount.clone(),
            paid_out,
            wallet_in,
            not_paid: not_paid
                .into_iter()
                .map(|(id, person_id, amount)| NotPaidLine {
                    line: Some(id),
                    person: Who::Known(person_id),
                    amount,
                    account: accounts.get(&id).cloned(),
                })
                .collect(),
            old_debts_paid,
            i_took: (!i_took.is_zero()).then_some(i_took),
            money_in_no_sale,
            said_total: row.said_total.clone(),
            stays_for_tomorrow,
            gap_answer: None,
            owed_before: debts.iter().map(|debt| (debt.person_id.to_string(), true)).collect(),
        };
        Ok(Self {
            row,
            receipt,
            shop,
            told,
            earlier,
            paid_into,
            first_number,
            debts,
            total_id,
            people,
            sold,
            income_account_id,
            income_category,
            vat_class,
            places: places.collect(),
            drawer_now,
            moved_to,
            accounts,
            accounts_of_debts,
            start_row,
            took_row,
        })
    }

    /// The account of the saved sales, with the tax labels that they have. It may be inactive by now.
    pub async fn income(&self, workspace_id: Uuid) -> laravel::Result<Account> {
        let account = sales_account(workspace_id, self.income_account_id).await?;
        Ok(Account {
            bir_income_category: self.income_category.clone(),
            vat_classification: self.vat_class.clone(),
            ..account
        })
    }

    /// The account against the first number that a typed morning gave.
    pub fn start_account(&self) -> Option<CostAccount> {
        self.accounts.get(&self.start_row?).cloned()
    }

    pub fn took_account(&self) -> Option<CostAccount> {
        self.accounts.get(&self.took_row?).cloned()
    }

    pub fn gap_account(&self) -> Option<CostAccount> {
        self.accounts.get(&self.row.id).cloned()
    }

    /// An account of the debt from before of this person. A day has one such debt for a person at most.
    pub fn account_of_debt(&self, person_id: Uuid, is_owed: bool) -> Option<&CostAccount> {
        let mut accounts = self.accounts_of_debts.iter();
        accounts
            .find(|(person, owed, _)| *person == person_id && *owed == is_owed)
            .map(|(.., account)| account)
    }

    /// What the rows of the day have. It is the only list of what stays valid.
    pub fn held(&self) -> Held {
        let mut held = Held::default();
        for kind in RowKind::all() {
            self.hold(kind, &mut held);
        }
        let of_places = held.places.iter().filter_map(|place_id| self.places.get(place_id));
        held.accounts.extend(of_places.map(|place| place.account_id));
        held
    }

    fn hold(&self, kind: RowKind, held: &mut Held) {
        let drawer = self.shop.drawer_place_id;
        match kind {
            RowKind::Cost => {
                for line in &self.told.paid_out {
                    held.add(line.person.as_ref().and_then(known), line.from, line.account.as_ref());
                }
            }
            RowKind::EarlierCost => {
                for cost in &self.earlier {
                    let person = cost.person.as_ref().map(|person| person.id);
                    held.add(person, drawer, Some(&cost.account));
                }
            }
            RowKind::NotPaid => {
                for line in &self.told.not_paid {
                    held.add(known(&line.person), None, line.account.as_ref());
                }
            }
            RowKind::OldDebtPaid => {
                for line in &self.told.old_debts_paid {
                    held.add(known(&line.person), line.place, line.account.as_ref());
                }
            }
            RowKind::OwnerPut | RowKind::Deposit | RowKind::Borrowed => {
                let lines = self.told.money_in_no_sale.iter();
                for line in lines.filter(|line| line.why.kind() == kind) {
                    held.add(line.why.person().and_then(known), line.place, line.account.as_ref());
                }
            }
            RowKind::OwnerTook => held.add(None, drawer, self.took_account().as_ref()),
            RowKind::Sale => {
                let said = self.told.wallet_in.iter().chain(&self.paid_into);
                held.places.extend(said.map(|(place_id, _)| *place_id).chain(drawer));
                held.accounts.push(self.income_account_id);
            }
            RowKind::Moved => held.add(None, self.moved_to, None),
            RowKind::Gap => held.add(None, None, self.gap_account().as_ref()),
            RowKind::DebtFromBefore => {
                held.people.extend(self.debts.iter().map(|debt| debt.person_id));
                let accounts = self.accounts_of_debts.iter();
                held.accounts.extend(accounts.map(|(.., account)| account.id));
            }
            RowKind::TypedMorning => held.add(None, drawer, self.start_account().as_ref()),
        }
    }

    /// Whether the day wrote down this debt from before.
    pub fn has_debt(&self, person_id: Uuid, amount: &Decimal) -> bool {
        self.debts
            .iter()
            .any(|debt| debt.person_id == person_id && debt.amount == *amount)
    }

    /// Everybody who has a row on the day, with their names.
    pub fn people_of_the_day(&self) -> Vec<(Uuid, String)> {
        let on_the_day = self.held().people;
        let people = self.people.iter().filter(|(id, _)| on_the_day.contains(id));
        people.cloned().collect()
    }

    /// The people with something not paid, or who paid an old debt.
    pub fn owing(&self) -> impl Iterator<Item = Uuid> {
        let not_paid = self.told.not_paid.iter().map(|line| &line.person);
        let people = not_paid.chain(self.told.old_debts_paid.iter().map(|line| &line.person));
        people.filter_map(known)
    }

    /// What this person paid of an old debt on the day.
    pub fn paid_by(&self, person_id: Uuid) -> Decimal {
        let lines = self.told.old_debts_paid.iter();
        lines
            .filter(|line| line.person == Who::Known(person_id))
            .map(|line| &line.amount)
            .sum()
    }

    pub fn numbers(&self) -> DayNumbers {
        let person = |who: &Who| match who {
            Who::Known(id) => Named {
                id: Some(*id),
                name: self
                    .people
                    .iter()
                    .find(|(known, _)| known == id)
                    .map(|(_, name)| name.clone())
                    .unwrap_or_default(),
            },
            Who::Named(name) => Named {
                id: None,
                name: name.clone(),
            },
        };
        let place = |id: Uuid| Named {
            id: Some(id),
            name: self.places.get(&id).map(|place| place.name.clone()).unwrap_or_default(),
        };
        let at_places = |numbers: &[(Uuid, Decimal)]| {
            let numbers = numbers.iter().map(|(place_id, amount)| PlaceNumber {
                place: place(*place_id),
                amount: amount.normalized(),
            });
            numbers.collect()
        };
        let drawer = place(self.shop.drawer_place_id.unwrap_or_default());
        let earlier = self.earlier.iter().map(|cost| PaidNumber {
            line: Some(cost.id),
            what: cost.what.clone(),
            amount: cost.amount.normalized(),
            person: cost.person.as_ref().map(|known| person(&Who::Known(known.id))),
            place: drawer.clone(),
            was_saved_before: true,
        });
        let of_the_closing = self.told.paid_out.iter().map(|cost| PaidNumber {
            line: cost.line,
            what: cost.what.clone(),
            amount: cost.amount.normalized(),
            person: cost.person.as_ref().map(person),
            place: place(cost.from.unwrap_or_default()),
            was_saved_before: false,
        });
        let not_paid = self.told.not_paid.iter().map(|sale| Numbered {
            line: sale.line,
            why: None,
            person: Some(person(&sale.person)),
            amount: sale.amount.normalized(),
            place: None,
        });
        let old_debts_paid = self.told.old_debts_paid.iter().map(|debt| Numbered {
            line: debt.line,
            why: None,
            person: Some(person(&debt.person)),
            amount: debt.amount.normalized(),
            place: debt.place.map(place),
        });
        let money_in_no_sale = self.told.money_in_no_sale.iter().map(|money| Numbered {
            line: money.line,
            why: Some(money.why.as_str()),
            person: money.why.person().map(person),
            amount: money.amount.normalized(),
            place: money.place.map(place),
        });
        let normalized = |amount: &Option<Decimal>| amount.as_ref().map(Decimal::normalized);
        DayNumbers {
            sold: self.sold.normalized(),
            paid_out: Decimal::default(),
            i_took: self.told.i_took.clone().unwrap_or_default().normalized(),
            drawer_now: normalized(&self.row.counted_amount),
            stays_for_tomorrow: self.stays().map(Decimal::normalized),
            to_box: None,
            said_total: normalized(&self.row.said_total),
            gap: normalized(&self.row.gap),
            gap_answer: self.row.gap_answer.clone(),
            costs: earlier.chain(of_the_closing).collect(),
            wallet_in: at_places(&self.told.wallet_in),
            paid_into: at_places(&self.paid_into),
            not_paid: not_paid.collect(),
            old_debts_paid: old_debts_paid.collect(),
            money_in_no_sale: money_in_no_sale.collect(),
        }
        .with_sums()
    }

    /// What was in the drawer for the day after.
    pub fn stays(&self) -> Option<&Decimal> {
        stays_in(&self.row)
    }
}

fn known(who: &Who) -> Option<Uuid> {
    match who {
        Who::Known(id) => Some(*id),
        Who::Named(_) => None,
    }
}

/// What a saved day left in the drawer for the day after.
pub(super) fn stays_in(day: &ShopDay) -> Option<&Decimal> {
    day.stays_for_tomorrow.as_ref().or(day.counted_amount.as_ref())
}

/// The place of money that is the drawer of this shop, also while the shop does not use it.
pub(super) async fn own_drawer(workspace_id: Uuid, shop_id: Uuid) -> laravel::Result<Option<Uuid>> {
    db::query!("SELECT id FROM financial_accounts WHERE workspace_id = {workspace_id} AND shop_id = {shop_id}")
        .scalar()
        .await
}

/// The number that was said for each place.
///
/// Decided: it is read from the receipt and not worked out from the rows, because a place whose money was all no sale has
/// a number and no row of a sale. The price is that the receipt of a fix repeats these numbers.
fn said_for_places(receipt: &Receipt) -> laravel::Result<Vec<(Uuid, Decimal)>> {
    #[derive(Deserialize)]
    struct Said {
        place: Uuid,
        amount: Decimal,
    }
    let said = match receipt.records[0].get("wallet_in") {
        Some(said) => said.clone(),
        None => receipt.blanks.get("wallet_in").cloned().unwrap_or_else(|| json!([])),
    };
    let said: Vec<Said> = serde_json::from_value(said)?;
    Ok(said.into_iter().map(|said| (said.place, said.amount)).collect())
}

/// The accounts that the receipt of the day names for its rows.
async fn accounts_of_rows(workspace_id: Uuid, receipt: &Receipt) -> laravel::Result<BTreeMap<Uuid, CostAccount>> {
    #[derive(Deserialize)]
    struct AccountOfRow {
        row: Uuid,
        account: Uuid,
    }
    let Some(named) = receipt.records[0].get("accounts") else {
        return Ok(BTreeMap::new());
    };
    let named: Vec<AccountOfRow> = serde_json::from_value(named.clone())?;
    let ids: Vec<String> = named.iter().map(|named| named.account.to_string()).collect();
    let ids = ids.join(",");
    let accounts: Vec<CostAccount> = db::query!(
        "SELECT id, account_number, name FROM accounts
         WHERE workspace_id = {workspace_id} AND id = ANY(string_to_array({ids}, ',')::uuid[])"
    )
    .select_as()
    .await?;
    let of_row = |named: &AccountOfRow| {
        let account = accounts.iter().find(|account| account.id == named.account)?;
        Some((named.row, account.clone()))
    };
    Ok(named.iter().filter_map(of_row).collect())
}

/// Every cost of the day that counts, with the place that paid it.
async fn costs_of(workspace_id: Uuid, shop_id: Uuid, day: Date) -> laravel::Result<Vec<CostRow>> {
    db::query!(
        "SELECT c.id, c.shop_day_id, c.what, c.total AS amount, c.person_id, c.rev, c.account_id, a.account_number,
                a.name AS account, m.place_id
         FROM costs c
         JOIN accounts a ON a.workspace_id = c.workspace_id AND a.id = c.account_id
         JOIN money_lines m ON m.workspace_id = c.workspace_id AND m.cost_id = c.id AND m.state = 'counted'
         WHERE c.workspace_id = {workspace_id} AND c.shop_id = {shop_id} AND c.day = {day} AND c.state = 'counted'
           AND c.came_from <> 'start'
         ORDER BY c.created_at, c.total DESC, c.id"
    )
    .select_as()
    .await
}

/// Decided: a day that is not saved shows its costs and no number of the drawer, so that the person counts first. The
/// price is that the morning number is seen only on the card of the closing.
pub(super) async fn show(workspace_id: Uuid, blanks: &Blanks) -> laravel::Result<Value> {
    let shop_id = blanks.id("shop").expect("a needed blank");
    let day = blanks.day("day").expect("a needed blank");
    in_one_version(
        move || evening::row_of_day(workspace_id, shop_id, day),
        move |row| show_as(workspace_id, shop_id, day, row),
    )
    .await
}

/// The day with this row.
async fn show_as(workspace_id: Uuid, shop_id: Uuid, day: Date, row: Option<ShopDay>) -> laravel::Result<Value> {
    let state = row.as_ref().map(|row| row.state.clone());
    let shop = open_shop(workspace_id, shop_id).await?;
    let (currency, _) = evening::business(workspace_id).await?;
    let costs = costs_of(workspace_id, shop_id, day).await?;
    let mut shown = json!({
        "shop": { "id": shop.id, "name": shop.name },
        "day": day,
        "currency": currency,
    });

    let saved = match row.filter(|row| row.state == "saved") {
        Some(row) => Some(SavedEvening::of(workspace_id, row).await?),
        None => None,
    };
    let numbers = saved.as_ref().map(SavedEvening::numbers);
    let is_in_the_numbers = |cost: &CostRow| {
        let mut costs = numbers.iter().flat_map(|numbers| &numbers.costs);
        costs.any(|counted| counted.line == Some(cost.id))
    };
    let other_costs: Vec<Value> = costs
        .iter()
        .filter(|cost| !is_in_the_numbers(cost))
        .map(|cost| json!({ "what": cost.what, "amount": cost.amount.normalized() }))
        .collect();
    shown["other_costs"] = json!(other_costs);
    shown["numbers"] = json!(numbers);
    if let Some(saved) = saved {
        shown["state"] = json!("saved");
        shown["saved_at"] = json!(saved.row.saved_at);
        shown["receipt_id"] = json!(saved.receipt.id);
        shown["drawer_id"] = json!(saved.shop.drawer_place_id);
    } else {
        let is_open_day = shop
            .open_days
            .contains(&day.weekday().to_monday_one_offset().to_string());
        let is_rest_day = state.as_deref() == Some("rest") || (!is_open_day && costs.is_empty());
        shown["state"] = json!(if is_rest_day { "rest" } else { "open" });
    }
    Ok(shown)
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::{IS_CHANGING, in_one_version};

    /// A row that changes during the first reads, and what the third read or an earlier one gives.
    #[laravel::test]
    async fn a_day_is_read_again_while_it_changes() {
        for (changes, reads, answer) in [(0, 1, Ok(0)), (1, 2, Ok(1)), (2, 3, Ok(2)), (3, 3, Err(IS_CHANGING))] {
            let (version, read) = (Cell::new(0), Cell::new(0));
            let shown = in_one_version(
                async || Ok(version.get()),
                async |seen: i32| {
                    read.set(read.get() + 1);
                    if version.get() < changes {
                        version.set(version.get() + 1);
                    }
                    Ok(seen)
                },
            )
            .await;
            assert_eq!(shown.map_err(|error| error.to_string()), answer.map_err(str::to_string));
            assert_eq!(read.get(), reads, "{changes} changes");
        }
    }
}
