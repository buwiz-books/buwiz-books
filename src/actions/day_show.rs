//! One day of a shop in simple numbers. It only reads.

use std::collections::{BTreeMap, BTreeSet};

use laravel::db;
use laravel::numeric::Decimal;
use laravel::str::Uuid;
use laravel::time::civil::Date;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::cost_words::CostAccount;
use super::day_close::{DayClose, DebtLine, MoneyInLine, NotPaidLine, OLD_DEBT, PaidLine, START, WhyIn, sales_account};
use super::day_sum::Role;
use super::evening::{self, Person};
use super::kinds::{Blanks, Who};
use super::receipts::Receipt;
use super::shop_save::open_shop;
use crate::models::{Account, Shop, ShopDay};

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

/// A line of an entry that stands for the day, or for a debt from before that it wrote down.
#[derive(db::FromRow)]
struct StandingLine {
    part: String,
    account_id: Uuid,
    account_number: String,
    account: String,
    person_id: Option<Uuid>,
    amount: Decimal,
    is_of_a_place: bool,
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
    places: BTreeMap<Uuid, String>,
    /// The places that the day has already.
    pub places_of_the_day: BTreeSet<Uuid>,
    standing: Vec<StandingLine>,
}

impl SavedEvening {
    pub async fn of(workspace_id: Uuid, row: ShopDay) -> laravel::Result<Self> {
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
        let places: Vec<(Uuid, String)> =
            db::query!("SELECT id, name FROM financial_accounts WHERE workspace_id = {workspace_id}")
                .select_as()
                .await?;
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
                })
            })
            .collect();
        let i_took: Decimal = of_why("owner_took").map(|(_, _, _, amount, ..)| amount).sum();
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
        let standing: Vec<StandingLine> = db::query!(
            "SELECT source.part, a.id AS account_id, a.account_number, a.name AS account, l.party_id AS person_id,
                    l.debit - l.credit AS amount,
                    EXISTS (
                        SELECT 1 FROM financial_accounts p
                        WHERE p.workspace_id = a.workspace_id AND p.account_id = a.id
                    ) AS is_of_a_place
             FROM entry_sources source
             JOIN journal_headers h ON h.workspace_id = source.workspace_id AND h.id = source.journal_id
             JOIN journal_lines l ON l.workspace_id = h.workspace_id AND l.journal_header_id = h.id
             JOIN accounts a ON a.workspace_id = l.workspace_id AND a.id = l.account_id
             WHERE source.workspace_id = {workspace_id} AND NOT source.takes_back AND h.reversed_by_journal_id IS NULL
               AND (
                   (source.record_type = 'shop_day' AND source.record_id = {day_id})
                   OR (source.record_type = 'sale' AND source.record_id IN (
                       SELECT id FROM sales
                       WHERE workspace_id = {workspace_id} AND shop_day_id = {day_id} AND kind = 'old_debt'
                         AND state = 'counted'
                   ))
               )
             ORDER BY source.record_type DESC, source.version, source.part, h.id, l.line_number"
        )
        .select_as()
        .await?;
        let places_of_the_day = money.iter().map(|(.., place_id, _)| *place_id);
        let places_of_the_day = places_of_the_day
            .chain(wallet_in.iter().map(|(place_id, _)| *place_id))
            .chain(shop.drawer_place_id)
            .collect();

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
            places: places.into_iter().collect(),
            places_of_the_day,
            standing,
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

    /// Every account in the entries of the day.
    pub fn accounts(&self) -> Vec<Uuid> {
        self.standing.iter().map(|line| line.account_id).collect()
    }

    /// The account that the day used for this, when the entries say it and not a place, the shop or a cost.
    ///
    /// Decided: a day that is posted again keeps the accounts that it had, also when a mapping points at another one by
    /// now, so that only the numbers change. The price is that a new mapping counts from the next day that is closed.
    pub fn account_of(&self, role: &Role) -> Option<CostAccount> {
        let of_parts = |parts: &[&str], is_it: &dyn Fn(&StandingLine) -> bool| {
            let mut lines = self.standing.iter();
            lines.find(|line| parts.contains(&line.part.as_str()) && !line.is_of_a_place && is_it(line))
        };
        let of_person = |wanted: &dyn Fn(&WhyIn) -> bool| {
            let money = self.told.money_in_no_sale.iter().filter(|money| wanted(&money.why));
            let people: BTreeSet<Uuid> = money.clone().filter_map(|money| known(money.why.person()?)).collect();
            people.into_iter().find_map(|person_id| {
                let of_this = money
                    .clone()
                    .filter(|money| money.why.person() == Some(&Who::Known(person_id)));
                let amount: Decimal = of_this.map(|money| &money.amount).sum();
                of_parts(&["other_in"], &|line| {
                    line.person_id == Some(person_id) && line.amount == -&amount
                })
            })
        };
        let line = match role {
            Role::Owes(_) => of_parts(&["sales", "old_debts", OLD_DEBT], &|line| line.person_id.is_some()),
            Role::OwnerTook => of_parts(&["owner"], &|_| true),
            Role::OwnerPut => of_parts(&["other_in", START, OLD_DEBT], &|line| line.person_id.is_none()),
            Role::Gap => of_parts(&["sales"], &|line| {
                line.person_id.is_none() && line.account_id != self.income_account_id
            }),
            Role::Deposit(_) => of_person(&|why| matches!(why, WhyIn::Deposit(_))),
            Role::Borrowed(_) => of_person(&|why| matches!(why, WhyIn::Borrowed(_))),
            Role::Place(_) | Role::Sales | Role::Cost(_) => None,
        }?;
        Some(CostAccount {
            id: line.account_id,
            account_number: line.account_number.clone(),
            name: line.account.clone(),
        })
    }

    /// Whether the day wrote down this debt from before.
    pub fn has_debt(&self, person_id: Uuid, amount: &Decimal) -> bool {
        self.debts
            .iter()
            .any(|debt| debt.person_id == person_id && debt.amount == *amount)
    }

    /// Everybody who has a line on the day.
    pub fn people_of_the_day(&self) -> Vec<(Uuid, String)> {
        let of_costs = self.told.paid_out.iter().filter_map(|line| line.person.as_ref());
        let of_money = self.told.money_in_no_sale.iter().filter_map(|line| line.why.person());
        let on_the_day: BTreeSet<Uuid> = self.owing().chain(of_costs.chain(of_money).filter_map(known)).collect();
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
            name: self.places.get(&id).cloned().unwrap_or_default(),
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
    let shop = open_shop(workspace_id, shop_id).await?;
    let (currency, _) = evening::business(workspace_id).await?;
    let costs = costs_of(workspace_id, shop_id, day).await?;
    let mut shown = json!({
        "shop": { "id": shop.id, "name": shop.name },
        "day": day,
        "currency": currency,
    });

    let saved = match evening::saved_day(workspace_id, shop_id, day).await? {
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
    } else {
        let state: Option<String> = db::query!(
            "SELECT state FROM shop_days
             WHERE workspace_id = {workspace_id} AND shop_id = {shop_id} AND day = {day}"
        )
        .scalar()
        .await?;
        let is_open_day = shop
            .open_days
            .contains(&day.weekday().to_monday_one_offset().to_string());
        let is_rest_day = state.as_deref() == Some("rest") || (!is_open_day && costs.is_empty());
        shown["state"] = json!(if is_rest_day { "rest" } else { "open" });
    }
    Ok(shown)
}
