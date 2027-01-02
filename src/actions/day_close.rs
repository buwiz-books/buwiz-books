//! Closes the day of a shop: one press saves the whole evening.

use std::collections::{BTreeMap, BTreeSet};

use laravel::db;
use laravel::numeric::Decimal;
use laravel::str::{self, Uuid};
use laravel::time::civil::Date;
use serde_json::{Value, json};

use super::answers::{UnknownWord, ask_about, cost_account};
use super::books::{self, Part, PlannedLine, Record};
use super::cost_words::CostAccount;
use super::day_rest::missing_days;
use super::day_show::{
    DayNumbers, EarlierCost, Named, Numbered, PaidNumber, PlaceNumber, RowKind, SavedDebt, SavedEvening,
};
use super::day_sum::{
    BOX_AT_HOME, CanNotBe, DRAWER, Drawer, Evening, MoneyIn, NotPaid, OldDebt, OtherIn, PaidOut, Role, Said, Sum,
};
use super::door::{Answer, Answers, Plan, Question, Save, Work, Written};
use super::evening::{
    self, CUSTOMER_DEPOSITS, FIRST_DAY, LineAccount, People, Person, Without, assert_nobody_paid_too_much, debt_moves,
    least_owed_from, moved_in_place, saved_record, version_that_counts,
};
use super::kinds::{Blanks, Filled, Kind, NeedsBlank, Who, name_key};
use super::receipts::Receipt;
use super::shop_save::open_shop;
use super::start_numbers::{InPlace, Start, assert_can_be_the_first_number, assert_fits_the_first_day};
use super::undo::with_accounts;
use crate::accounting::PeriodCloseService;
use crate::accounting::accounts_service::MappedAccount;
use crate::accounting::journal::DoorLine;
use crate::knock::close_question;
use crate::models::{Account, Shop, ShopDay, ShopPlace};

const BORROWED: MappedAccount = MappedAccount {
    source_key: "borrowed",
    name: "Borrowed Money",
    account_type: "liability",
    subtype: "short_term_loan",
    first_number: 20300,
};

/// The part of an old debt that nobody wrote down before. It has its own entry, on the day that the debt begins.
pub(super) const OLD_DEBT: &str = "old_debt";

/// The part of a morning that was typed, as in the entry of the first numbers.
pub(super) const START: &str = "start";

#[derive(Clone)]
pub(crate) struct DayClose {
    pub(super) shop_id: Uuid,
    pub(super) day: Date,
    pub(super) drawer_start: Option<Decimal>,
    pub(super) drawer_now: Option<Decimal>,
    pub(super) paid_out: Vec<PaidLine>,
    pub(super) wallet_in: Vec<(Uuid, Decimal)>,
    pub(super) not_paid: Vec<NotPaidLine>,
    pub(super) old_debts_paid: Vec<DebtLine>,
    pub(super) i_took: Option<Decimal>,
    pub(super) money_in_no_sale: Vec<MoneyInLine>,
    pub(super) said_total: Option<Decimal>,
    pub(super) stays_for_tomorrow: Option<Decimal>,
    pub(super) gap_answer: Option<String>,
    pub(super) owed_before: BTreeMap<String, bool>,
}

// In each line, `line` is the row that a fix writes again. A closing has none.

#[derive(Clone)]
pub(super) struct PaidLine {
    pub line: Option<Uuid>,
    pub what: String,
    pub amount: Decimal,
    pub person: Option<Who>,
    pub from: Option<Uuid>,
    /// The account that the cost has already. Without one the words choose it.
    pub account: Option<CostAccount>,
}

#[derive(Clone)]
pub(super) struct NotPaidLine {
    pub line: Option<Uuid>,
    pub person: Who,
    pub amount: Decimal,
    /// The account that the line has already. Without one it takes the account of today.
    pub account: Option<CostAccount>,
}

#[derive(Clone)]
pub(super) struct DebtLine {
    pub line: Option<Uuid>,
    pub person: Who,
    pub amount: Decimal,
    pub place: Option<Uuid>,
    /// The account that the line has already. Without one it takes the account of today.
    pub account: Option<CostAccount>,
}

#[derive(Clone)]
pub(super) struct MoneyInLine {
    pub line: Option<Uuid>,
    pub why: WhyIn,
    pub amount: Decimal,
    pub place: Option<Uuid>,
    /// The account that the line has already. Without one it takes the account of today.
    pub account: Option<CostAccount>,
}

/// Why money came in that is no sale. A deposit and a loan have a person, and the owner needs none.
#[derive(Clone)]
pub(super) enum WhyIn {
    OwnerPut,
    Deposit(Who),
    Borrowed(Who),
}

pub(super) const NAME_THE_PERSON: &str =
    "Name the person for a deposit and for borrowed money, and nobody for money of the owner.";

impl WhyIn {
    pub fn of(why: &str, person: Option<Who>) -> Option<Self> {
        match (why, person) {
            ("owner_put", None) => Some(Self::OwnerPut),
            ("deposit", Some(who)) => Some(Self::Deposit(who)),
            ("borrowed", Some(who)) => Some(Self::Borrowed(who)),
            _ => None,
        }
    }

    pub fn person(&self) -> Option<&Who> {
        match self {
            Self::OwnerPut => None,
            Self::Deposit(who) | Self::Borrowed(who) => Some(who),
        }
    }

    pub fn kind(&self) -> RowKind {
        match self {
            Self::OwnerPut => RowKind::OwnerPut,
            Self::Deposit(_) => RowKind::Deposit,
            Self::Borrowed(_) => RowKind::Borrowed,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::OwnerPut => "owner_put",
            Self::Deposit(_) => "deposit",
            Self::Borrowed(_) => "borrowed",
        }
    }
}

impl Work for DayClose {
    type Plan = DayPlan;

    fn read(blanks: &Blanks) -> Result<Self, Vec<NeedsBlank>> {
        let mut needs = Vec::new();
        for name in ["paid_out", "not_paid", "old_debts_paid", "money_in_no_sale"] {
            let mut amounts = blanks.lines(name).iter().map(|line| line.money("amount"));
            if amounts.any(|amount| amount.is_some_and(|amount| amount.is_zero())) {
                needs.push(NeedsBlank::new(
                    name,
                    "Write an amount above zero, or leave the line out.",
                ));
            }
        }
        let money_in_no_sale: Vec<MoneyInLine> = blanks
            .lines("money_in_no_sale")
            .iter()
            .filter_map(|line| {
                Some(MoneyInLine {
                    line: None,
                    why: WhyIn::of(&line.words("why").expect("a needed blank"), line.who("person"))?,
                    amount: amount_of(line),
                    place: line.id("place"),
                    account: None,
                })
            })
            .collect();
        if money_in_no_sale.len() < blanks.lines("money_in_no_sale").len() {
            needs.push(NeedsBlank::new("money_in_no_sale", NAME_THE_PERSON));
        }
        let wallet_in: Vec<(Uuid, Decimal)> = blanks
            .lines("wallet_in")
            .iter()
            .map(|line| (line.id("place").expect("a needed blank"), amount_of(line)))
            .collect();
        if wallet_in
            .iter()
            .map(|(place_id, _)| place_id)
            .collect::<BTreeSet<_>>()
            .len()
            < wallet_in.len()
        {
            needs.push(NeedsBlank::new("wallet_in", "Write each place once."));
        }
        if !needs.is_empty() {
            return Err(needs);
        }
        let person = |line: &Blanks| line.who("person").expect("a needed blank");
        let not_paid = blanks.lines("not_paid").iter();
        let old_debts_paid = blanks.lines("old_debts_paid").iter();
        let paid_out = blanks.lines("paid_out").iter().map(|line| PaidLine {
            line: None,
            what: line.words("what").expect("a needed blank"),
            amount: amount_of(line),
            person: line.who("person"),
            from: line.id("from"),
            account: None,
        });
        Ok(Self {
            shop_id: blanks.id("shop").expect("a needed blank"),
            day: blanks.day("day").expect("a needed blank"),
            drawer_start: blanks.money("drawer_start"),
            drawer_now: blanks.money("drawer_now"),
            paid_out: paid_out.collect(),
            wallet_in,
            not_paid: not_paid
                .map(|line| NotPaidLine {
                    line: None,
                    person: person(line),
                    amount: amount_of(line),
                    account: None,
                })
                .collect(),
            old_debts_paid: old_debts_paid
                .map(|line| DebtLine {
                    line: None,
                    person: person(line),
                    amount: amount_of(line),
                    place: line.id("place"),
                    account: None,
                })
                .collect(),
            i_took: blanks.money("i_took"),
            money_in_no_sale,
            said_total: blanks.money("said_total"),
            stays_for_tomorrow: blanks.money("stays_for_tomorrow"),
            gap_answer: None,
            owed_before: BTreeMap::new(),
        })
    }

    fn hear(&mut self, answers: &Answers) {
        self.gap_answer.clone_from(&answers.gap);
        self.owed_before.clone_from(&answers.owed_before);
    }

    /// Decided: the phone makes the key, and not the shop and the day, because a day that was taken back is closed again.
    /// The price is that a second phone is told about the saved day by `still_open` and not by the key.
    fn own_key(&self) -> Option<String> {
        None
    }

    async fn hold(&self, workspace_id: Uuid) -> laravel::Result<()> {
        evening::hold_day(workspace_id, self.shop_id, self.day).await?;
        evening::hold_shop(workspace_id, self.shop_id).await?;
        let shop_id = self.shop_id;
        let of_shop: Option<(Option<Uuid>, Option<Uuid>)> = db::query!(
            "SELECT drawer_place_id, box_place_id FROM shops WHERE workspace_id = {workspace_id} AND id = {shop_id}"
        )
        .select_one_as()
        .await?;
        let of_shop = of_shop
            .into_iter()
            .flat_map(|(drawer, at_home)| [drawer, at_home])
            .flatten();
        evening::hold_books(workspace_id, of_shop.chain(self.named_places())).await
    }

    async fn still_open(&self, workspace_id: Uuid) -> laravel::Result<()> {
        let Some(saved) = evening::saved_day(workspace_id, self.shop_id, self.day).await? else {
            return self.assert_nobody_is_in_both_lists(&mut People::of(workspace_id).await?);
        };
        Err(Answer::Refused {
            why: format!("{} is saved already. Nothing was changed.", self.day),
            receipt: evening::receipt_of(workspace_id, &saved).await?,
            fix_day: None,
        }
        .into())
    }

    /// Decided: a line is the same cost again when a cost of that day has its words and its amount, by the rule of
    /// `cost.save`. One yes counts for all of them, and a line that is the same cost is left out of the card. The price
    /// is one question for two equal costs.
    async fn same_again(&self, workspace_id: Uuid) -> laravel::Result<Option<String>> {
        let lines = self
            .paid_out
            .iter()
            .map(|line| (line.what.clone(), line.amount.clone()));
        saved_again(workspace_id, self.shop_id, self.day, lines.collect()).await
    }

    fn books_on(&self) -> Option<Date> {
        Some(self.day)
    }

    async fn plan(self, workspace_id: Uuid) -> laravel::Result<DayPlan> {
        let people = People::of(workspace_id).await?;
        self.plan_evening(workspace_id, people, None).await
    }
}

/// What a fix keeps of the saved day: everything that is no line of the evening.
#[derive(Clone, Copy)]
pub(super) struct Again<'a> {
    pub saved: &'a SavedEvening,
    /// The costs that the drawer paid before the closing, as the fix leaves them.
    pub earlier: &'a [EarlierCost],
}

/// The question whether costs with the words and the amounts of these lines are others than the saved ones of that day.
pub(super) async fn saved_again(
    workspace_id: Uuid,
    shop_id: Uuid,
    day: Date,
    lines: Vec<(String, Decimal)>,
) -> laravel::Result<Option<String>> {
    let saved: Vec<(String, Decimal)> = db::query!(
        "SELECT what, total FROM costs
         WHERE workspace_id = {workspace_id} AND shop_id = {shop_id} AND day = {day} AND state = 'counted'
           AND came_from <> 'start'"
    )
    .select_as()
    .await?;
    let is_saved = |(what, amount): &&(String, Decimal)| {
        let mut saved = saved.iter();
        saved.any(|(saved_what, total)| name_key(saved_what) == name_key(what) && total == amount)
    };
    let again: Vec<String> = lines
        .iter()
        .filter(is_saved)
        .map(|(what, amount)| format!("{what} {amount}"))
        .collect();
    Ok((!again.is_empty()).then(|| {
        format!(
            "{} is saved for {day} already. Is this another one? If not, leave it out.",
            again.join(", ")
        )
    }))
}

impl DayClose {
    /// The places that the lines name.
    pub(super) fn named_places(&self) -> impl Iterator<Item = Uuid> {
        let named = self.wallet_in.iter().map(|(place_id, _)| *place_id);
        named
            .chain(self.paid_out.iter().filter_map(|line| line.from))
            .chain(self.old_debts_paid.iter().filter_map(|line| line.place))
            .chain(self.money_in_no_sale.iter().filter_map(|line| line.place))
    }

    /// The evening as it would be saved. A fix gives `again`: then the morning, the first number, the income account and
    /// the debts that did not change are the ones of the saved day.
    pub(super) async fn plan_evening(
        self,
        workspace_id: Uuid,
        mut people: People,
        again: Option<Again<'_>>,
    ) -> laravel::Result<DayPlan> {
        let (currency, timezone) = evening::business(workspace_id).await?;
        let shop = match again {
            Some(again) => again.saved.shop.clone(),
            None => open_shop(workspace_id, self.shop_id).await?,
        };
        let start = Start::of(workspace_id, shop.id).await?;
        assert_day_of_shop(self.day, &timezone, &shop, start.as_ref())?;
        let income = match again {
            Some(again) => again.saved.income(workspace_id).await?,
            None => account_for_sales(workspace_id, shop.income_account_id).await?,
        };
        assert_has_no_vat(&income)?;

        let held = again.map(|again| again.saved.held()).unwrap_or_default();
        let drawer_now = again.map_or(shop.drawer_place_id, |again| again.saved.drawer_now);
        let mut places = Places::of(workspace_id, &shop, drawer_now, held.places).await?;
        if let (Some(box_id), Some(_)) = (shop.box_place_id, &self.stays_for_tomorrow) {
            places.key(box_id).await?;
        }
        let CountedDrawer {
            drawer,
            saved_earlier,
            first_number,
        } = self.drawer(workspace_id, &shop, start.as_ref(), &places, again).await?;
        let mut told = self.told(workspace_id, &mut places, &mut people).await?;
        let (mut owed_from_before, mut paid_into) = self
            .owed_from_before(workspace_id, &mut told.old_debts, &told.said, again)
            .await?;
        let mut kept_debts = Vec::new();
        if let Some(Again { saved, .. }) = again {
            kept_debts.extend(saved.debts.iter().filter(|debt| {
                let mut owed = owed_from_before.iter();
                owed.any(|(person, amount)| person.id == debt.person_id && *amount == debt.amount)
            }));
            owed_from_before.retain(|(person, amount)| !saved.has_debt(person.id, amount));
            for (place_id, amount) in &saved.paid_into {
                let place = places.key(*place_id).await?;
                if told.said.iter().all(|said| said.place != place) {
                    let amount = amount.clone();
                    paid_into.push(Said { place, amount });
                }
            }
        }

        let sum = self
            .evening(drawer.clone(), &saved_earlier, &told, &paid_into)
            .sum()
            .map_err(|wrong| can_not_be(&wrong, &places))?;
        self.assert_places_have_begun(workspace_id, &places, &sum).await?;
        if let (Some(drawer), None) = (&drawer, again) {
            self.assert_next_day_fits(workspace_id, &shop, drawer).await?;
        }
        let gap_answer = self.answer_about_the_gap(&sum, again)?;

        let debt_day = DebtDay::of(workspace_id, start.as_ref(), self.day).await?;
        let accounts = Accounts {
            workspace_id,
            places: &places,
            told: &told,
            income: &income,
        };
        let single = match again {
            Some(Again { saved, .. }) => SingleLines {
                start: Booked::with(saved.start_account()),
                took: Booked::with(saved.took_account()),
                gap: Booked::with(saved.gap_account()),
            },
            None => SingleLines::default(),
        };
        let mut lines = first_number_lines(&accounts, first_number.as_ref(), &single.start).await?;
        lines.extend(evening_lines(&accounts, &sum, &people, &single).await?);
        let saved = again.map(|again| again.saved);
        lines.extend(old_debt_lines(&accounts, &owed_from_before, &debt_day, self.day, saved).await?);
        Ok(DayPlan {
            open_days_before: match self.day.yesterday() {
                Ok(yesterday) => missing_days(workspace_id, &shop, FIRST_DAY, yesterday).await?,
                Err(_) => Vec::new(),
            },
            replaces_total: again.map(|again| again.saved.total_id),
            kept_accounts: held.accounts,
            single,
            kept_debts: kept_debts.into_iter().cloned().collect(),
            day: self.day,
            said_total: self.said_total,
            i_took: self.i_took.unwrap_or_default(),
            saved_earlier,
            first_number,
            shop,
            currency,
            income,
            places,
            people,
            drawer,
            told,
            owed_from_before,
            debt_day,
            paid_into,
            sum,
            gap_answer,
            lines,
        })
    }
}

/// The lines of the evening, with their places and people.
struct Told {
    said: Vec<Said>,
    costs: Vec<PlannedCost>,
    not_paid: Vec<PlannedNotPaid>,
    other_in: Vec<PlannedMoneyIn>,
    old_debts: Vec<PlannedDebt>,
}

/// The row that a line gets, and the account that it has from the row before it.
struct Booked {
    row: Uuid,
    account: Option<CostAccount>,
}

impl Booked {
    fn with(account: Option<CostAccount>) -> Self {
        Self {
            row: str::uuid(),
            account,
        }
    }
}

/// The lines that an evening has once at most. The row of the gap is the day itself.
struct SingleLines {
    start: Booked,
    took: Booked,
    gap: Booked,
}

impl Default for SingleLines {
    fn default() -> Self {
        let new = || Booked::with(None);
        Self {
            start: new(),
            took: new(),
            gap: new(),
        }
    }
}

/// The day on which the old debts of a closing begin, and the date of their entries.
pub(super) struct DebtDay {
    pub first_day: Date,
    pub entry_day: Date,
}

impl DebtDay {
    /// Decided: an old debt begins on the first day of the shop, or on the day of the payment without first numbers. When
    /// that day is in the closed books, its entry is on the day that is closed, so that it is never after its payment.
    /// The price is that this month shows an old debt, with the first day as its tax day.
    async fn of(workspace_id: Uuid, start: Option<&Start>, day: Date) -> laravel::Result<Self> {
        let first_day = start.map_or(day, |start| start.first_day);
        let closed = PeriodCloseService::closed_through(workspace_id).await?;
        let is_closed = closed.is_some_and(|closed| first_day <= closed);
        Ok(Self {
            first_day,
            entry_day: if is_closed { day } else { first_day },
        })
    }
}

/// Where the accounts of the lines come from.
struct Accounts<'a> {
    workspace_id: Uuid,
    places: &'a Places,
    told: &'a Told,
    income: &'a Account,
}

impl Accounts<'_> {
    /// Decided: a line that stands keeps its account, also when a mapping points at another one by now, and a line that is
    /// added takes the account of today. The price is that one day can have two accounts for the same thing.
    async fn of(&self, role: &Role, kept: Option<&CostAccount>) -> laravel::Result<LineAccount> {
        let workspace_id = self.workspace_id;
        if let Some(account) = kept {
            return Ok(LineAccount::Known(account.clone()));
        }
        match role {
            Role::Place(key) => self.places.account(key).await,
            Role::Sales => Ok(LineAccount::Known(self.income.clone().into())),
            Role::Cost(position) => Ok(LineAccount::Known(self.told.costs[*position].account.clone())),
            Role::Owes(_) => LineAccount::mapped(workspace_id, "accounts_receivable").await,
            Role::OwnerTook => LineAccount::mapped(workspace_id, "owner_draw").await,
            Role::OwnerPut => LineAccount::mapped(workspace_id, "owner_equity").await,
            Role::Deposit(_) => LineAccount::when_needed(workspace_id, &CUSTOMER_DEPOSITS).await,
            Role::Borrowed(_) => LineAccount::when_needed(workspace_id, &BORROWED).await,
            Role::Gap => LineAccount::mapped(workspace_id, "drawer_gap").await,
        }
    }
}

/// The entry of a morning that was typed: the first number of the drawer, against Owner's Capital.
async fn first_number_lines(
    accounts: &Accounts<'_>,
    first_number: Option<&Decimal>,
    start: &Booked,
) -> laravel::Result<Vec<DayLine>> {
    let Some(amount) = first_number else {
        return Ok(Vec::new());
    };
    let line = |account, row, amount| DayLine {
        part: START,
        account,
        row,
        person: None,
        amount,
        on_another_day: None,
    };
    Ok(vec![
        line(
            accounts.of(&Role::Place(DRAWER.into()), None).await?,
            None,
            amount.clone(),
        ),
        line(
            accounts.of(&Role::OwnerPut, start.account.as_ref()).await?,
            Some(start.row),
            -amount,
        ),
    ])
}

/// The lines of the sum, each with the account and the person of its role.
async fn evening_lines(
    accounts: &Accounts<'_>,
    sum: &Sum,
    people: &People,
    single: &SingleLines,
) -> laravel::Result<Vec<DayLine>> {
    let told = accounts.told;
    // The sum gives the lines of each list in its order.
    let mut not_paid = told.not_paid.iter().map(|sale| &sale.booked);
    let mut old_debts = told.old_debts.iter().map(|debt| &debt.booked);
    let mut other_in = told.other_in.iter().map(|money| &money.booked);
    let mut lines = Vec::new();
    for part in &sum.parts {
        for line in &part.lines {
            let person = match &line.role {
                Role::Cost(position) => told.costs[*position].person.clone(),
                Role::Owes(id) | Role::Deposit(id) | Role::Borrowed(id) => Some(people.with_id(id)?),
                Role::Place(_) | Role::Sales | Role::OwnerTook | Role::OwnerPut | Role::Gap => None,
            };
            let booked = match &line.role {
                Role::Owes(_) if part.name == "sales" => not_paid.next(),
                Role::Owes(_) => old_debts.next(),
                Role::OwnerPut | Role::Deposit(_) | Role::Borrowed(_) => other_in.next(),
                Role::OwnerTook => Some(&single.took),
                Role::Gap => Some(&single.gap),
                Role::Place(_) | Role::Sales | Role::Cost(_) => None,
            };
            let kept = booked.and_then(|booked| booked.account.as_ref());
            lines.push(DayLine {
                part: part.name,
                account: accounts.of(&line.role, kept).await?,
                row: booked.map(|booked| booked.row),
                person,
                amount: line.amount.clone(),
                on_another_day: None,
            });
        }
    }
    Ok(lines)
}

/// Two lines for each debt from before, in the order of the debts. A debt that is written again keeps its accounts.
async fn old_debt_lines(
    accounts: &Accounts<'_>,
    owed_from_before: &[(Person, Decimal)],
    debt_day: &DebtDay,
    day: Date,
    saved: Option<&SavedEvening>,
) -> laravel::Result<Vec<DayLine>> {
    let &DebtDay { first_day, entry_day } = debt_day;
    let tax_day = (entry_day != first_day).then_some(first_day);
    let mut lines = Vec::new();
    for (person, amount) in owed_from_before {
        let person_id = person.id;
        for (role, person, amount) in [
            (Role::Owes(person.id.to_string()), Some(person.clone()), amount.clone()),
            (Role::OwnerPut, None, -amount),
        ] {
            let kept = saved.and_then(|saved| saved.account_of_debt(person_id, person.is_some()));
            lines.push(DayLine {
                part: OLD_DEBT,
                account: accounts.of(&role, kept).await?,
                row: None,
                person,
                amount,
                on_another_day: (first_day != day).then_some((entry_day, tax_day)),
            });
        }
    }
    Ok(lines)
}

fn amount_of(line: &Blanks) -> Decimal {
    line.money("amount").expect("a needed blank")
}

/// An income account of a shop or of a saved day, also when it is not active any more.
pub(super) async fn sales_account(workspace_id: Uuid, account_id: Uuid) -> laravel::Result<Account> {
    db::query!(
        "SELECT id, workspace_id, parent_id, account_number, name, account_type, subtype, normal_balance,
                currency_code, description, is_system, is_active, bir_income_category, vat_classification,
                is_vat_exempt, default_atc_code, created_at, updated_at
         FROM accounts
         WHERE workspace_id = {workspace_id} AND id = {account_id}"
    )
    .select_one_as()
    .await?
    .ok_or_else(|| laravel::Error::msg("The income account of this shop is gone"))
}

/// The income account of the shop, with the labels that the sale copies.
async fn account_for_sales(workspace_id: Uuid, account_id: Uuid) -> laravel::Result<Account> {
    let account = sales_account(workspace_id, account_id).await?;
    if !account.is_active {
        return Err(laravel::Error::msg(format!(
            "The income account '{} {}' of the shop is not active. Activate it first.",
            account.account_number, account.name
        )));
    }
    Ok(account)
}

fn assert_has_no_vat(account: &Account) -> laravel::Result<()> {
    if account.vat_classification.as_deref() == Some("vatable") {
        return Err(laravel::Error::msg(format!(
            "Shops can not add VAT to their sales yet, and the account {} is for sales with VAT. Nothing was saved.",
            account.name
        )));
    }
    Ok(())
}

/// The places of an evening under the names that the sum uses.
struct Places {
    workspace_id: Uuid,
    shop: Shop,
    /// The drawer that the shop uses now, also for a day that did not count it.
    drawer_now: Option<Uuid>,
    /// The places that the saved day has already.
    of_the_day: BTreeSet<Uuid>,
    by_key: BTreeMap<String, ShopPlace>,
}

impl Places {
    async fn of(
        workspace_id: Uuid,
        shop: &Shop,
        drawer_now: Option<Uuid>,
        of_the_day: BTreeSet<Uuid>,
    ) -> laravel::Result<Self> {
        let mut places = Self {
            workspace_id,
            shop: shop.clone(),
            drawer_now,
            of_the_day,
            by_key: BTreeMap::new(),
        };
        if let Some(drawer_id) = shop.drawer_place_id {
            places.key(drawer_id).await?;
        }
        Ok(places)
    }

    async fn key(&mut self, place_id: Uuid) -> laravel::Result<String> {
        let key = if self.shop.drawer_place_id == Some(place_id) {
            DRAWER.to_string()
        } else if self.shop.box_place_id == Some(place_id) {
            BOX_AT_HOME.to_string()
        } else {
            place_id.to_string()
        };
        if !self.by_key.contains_key(&key) {
            let place = if self.of_the_day.contains(&place_id) {
                evening::place_as_saved(self.workspace_id, place_id).await?
            } else {
                evening::place_of(self.workspace_id, self.shop.id, self.drawer_now, place_id).await?
            };
            self.by_key.insert(key.clone(), place);
        }
        Ok(key)
    }

    /// Decided: a line without a place means the drawer, because that is where most of the evening happens. The card
    /// shows the place before Save. The price is that a shop without a drawer has to choose one in each line.
    async fn key_or_drawer(&mut self, blank: &'static str, place_id: Option<Uuid>) -> laravel::Result<String> {
        match place_id.or(self.shop.drawer_place_id) {
            Some(place_id) => self.key(place_id).await,
            None => Err(Answer::needs(
                blank,
                "This shop has no drawer. Choose a place in each line.",
            )),
        }
    }

    async fn for_money_in(&mut self, blank: &'static str, place_id: Option<Uuid>) -> laravel::Result<String> {
        let key = self.key_or_drawer(blank, place_id).await?;
        evening::assert_holds_money(self.get(&key)?)?;
        Ok(key)
    }

    async fn account(&self, key: &str) -> laravel::Result<LineAccount> {
        let place = self.get(key)?;
        if self.of_the_day.contains(&place.id) {
            LineAccount::of_place_as_saved(self.workspace_id, place).await
        } else {
            LineAccount::of_place(self.workspace_id, place).await
        }
    }

    fn get(&self, key: &str) -> laravel::Result<&ShopPlace> {
        self.by_key
            .get(key)
            .ok_or_else(|| laravel::Error::msg("A place of this evening is missing"))
    }
}

struct PlannedCost {
    line: Option<Uuid>,
    what: String,
    amount: Decimal,
    person: Option<Person>,
    from: String,
    account: CostAccount,
    unknown: Option<UnknownWord>,
}

impl PlannedCost {
    fn for_the_sum(&self) -> PaidOut {
        PaidOut {
            from: self.from.clone(),
            amount: self.amount.clone(),
        }
    }
}

struct PlannedNotPaid {
    line: Option<Uuid>,
    booked: Booked,
    person: Person,
    amount: Decimal,
}

struct PlannedDebt {
    line: Option<Uuid>,
    booked: Booked,
    person: Person,
    amount: Decimal,
    place: String,
}

impl PlannedDebt {
    fn for_the_sum(&self) -> OldDebt {
        OldDebt {
            person: self.person.id.to_string(),
            place: self.place.clone(),
            amount: self.amount.clone(),
        }
    }
}

struct PlannedMoneyIn {
    line: Option<Uuid>,
    booked: Booked,
    why: MoneyIn,
    amount: Decimal,
    person: Option<Person>,
    place: String,
}

impl PlannedMoneyIn {
    fn for_the_sum(&self) -> OtherIn {
        OtherIn {
            why: self.why.clone(),
            place: self.place.clone(),
            amount: self.amount.clone(),
        }
    }

    fn why(&self) -> &'static str {
        match self.why {
            MoneyIn::OwnerPut => "owner_put",
            MoneyIn::Deposit { .. } => "deposit",
            MoneyIn::Borrowed { .. } => "borrowed",
        }
    }
}

fn check_numbers(words: String) -> laravel::Error {
    Answer::asks(Question::CheckNumbers { words })
}

fn can_not_be(wrong: &CanNotBe, places: &Places) -> laravel::Error {
    match wrong {
        CanNotBe::BelowZero { place, sales } => {
            let name = places.get(place).map_or(place.as_str(), |place| &place.name);
            check_numbers(format!(
                "{name} would have sold {}. Check its numbers, what was paid out, and the old debts.",
                sales.normalized()
            ))
        }
        CanNotBe::StaysMoreThanCounted { now, stays } => check_numbers(format!(
            "{stays} can not stay for tomorrow: there is {now} in the drawer."
        )),
    }
}

/// What a closing knows about the drawer. All of it is empty for a shop without a drawer.
#[derive(Default)]
struct CountedDrawer {
    drawer: Option<Drawer>,
    /// The costs that it paid earlier that day.
    saved_earlier: Vec<(String, Decimal)>,
    /// A morning that was typed by hand, and that the books do not have yet.
    first_number: Option<Decimal>,
}

/// A day that has come, and that is not before the first day of the shop.
pub(super) fn assert_day_of_shop(day: Date, timezone: &str, shop: &Shop, start: Option<&Start>) -> laravel::Result<()> {
    if day > evening::shop_today(timezone, shop) {
        return Err(laravel::Error::msg("This day is after today."));
    }
    if day < FIRST_DAY {
        return Err(laravel::Error::msg("This day is too long ago. Check the year."));
    }
    match start {
        Some(start) if day < start.first_day => Err(laravel::Error::msg(format!(
            "The first day of this shop is {}. Choose that day or a later one.",
            start.first_day
        ))),
        Some(_) | None => Ok(()),
    }
}

impl DayClose {
    async fn told(&self, workspace_id: Uuid, places: &mut Places, people: &mut People) -> laravel::Result<Told> {
        let mut said = Vec::new();
        for (place_id, amount) in &self.wallet_in {
            if [places.shop.drawer_place_id, places.drawer_now].contains(&Some(*place_id)) {
                return Err(Answer::needs("wallet_in", "The drawer is counted. Leave it out here."));
            }
            said.push(Said {
                place: places.for_money_in("wallet_in", Some(*place_id)).await?,
                amount: amount.clone(),
            });
        }
        let mut costs = Vec::new();
        for line in &self.paid_out {
            let (account, unknown) = match &line.account {
                Some(account) => (account.clone(), None),
                None => cost_account(workspace_id, &line.what).await?,
            };
            costs.push(PlannedCost {
                line: line.line,
                what: line.what.clone(),
                amount: line.amount.clone(),
                person: line.person.as_ref().map(|who| people.find(who)).transpose()?,
                from: places.key_or_drawer("paid_out", line.from).await?,
                account,
                unknown,
            });
        }
        let mut not_paid = Vec::new();
        for line in &self.not_paid {
            not_paid.push(PlannedNotPaid {
                line: line.line,
                booked: Booked::with(line.account.clone()),
                person: people.find(&line.person)?,
                amount: line.amount.clone(),
            });
        }
        let mut other_in = Vec::new();
        for line in &self.money_in_no_sale {
            let person = line.why.person().map(|who| people.find(who)).transpose()?;
            let key = person.as_ref().map(|person| person.id.to_string()).unwrap_or_default();
            other_in.push(PlannedMoneyIn {
                line: line.line,
                booked: Booked::with(line.account.clone()),
                why: match line.why {
                    WhyIn::OwnerPut => MoneyIn::OwnerPut,
                    WhyIn::Deposit(_) => MoneyIn::Deposit { person: key },
                    WhyIn::Borrowed(_) => MoneyIn::Borrowed { person: key },
                },
                amount: line.amount.clone(),
                person,
                place: places.for_money_in("money_in_no_sale", line.place).await?,
            });
        }
        let mut old_debts = Vec::new();
        for line in &self.old_debts_paid {
            old_debts.push(PlannedDebt {
                line: line.line,
                booked: Booked::with(line.account.clone()),
                person: people.find(&line.person)?,
                amount: line.amount.clone(),
                place: places.for_money_in("old_debts_paid", line.place).await?,
            });
        }
        Ok(Told {
            said,
            costs,
            not_paid,
            other_in,
            old_debts,
        })
    }

    fn evening(
        &self,
        drawer: Option<Drawer>,
        saved_earlier: &[(String, Decimal)],
        told: &Told,
        paid_into: &[Said],
    ) -> Evening {
        Evening {
            drawer,
            saved_earlier: saved_earlier.iter().map(|(_, amount)| amount).sum(),
            paid_out: told.costs.iter().map(PlannedCost::for_the_sum).collect(),
            i_took: self.i_took.clone().unwrap_or_default(),
            said: told.said.clone(),
            paid_into: paid_into.to_vec(),
            not_paid: told
                .not_paid
                .iter()
                .map(|sale| NotPaid {
                    person: sale.person.id.to_string(),
                    amount: sale.amount.clone(),
                })
                .collect(),
            old_debts: told.old_debts.iter().map(PlannedDebt::for_the_sum).collect(),
            other_in: told.other_in.iter().map(PlannedMoneyIn::for_the_sum).collect(),
            said_total: self.said_total.clone(),
        }
    }

    /// Every place that the sum writes to has its first number on this day or before, or none.
    async fn assert_places_have_begun(&self, workspace_id: Uuid, places: &Places, sum: &Sum) -> laravel::Result<()> {
        let mut written_to = BTreeSet::new();
        for line in sum.parts.iter().flat_map(|part| &part.lines) {
            if let Role::Place(key) = &line.role
                && written_to.insert(key)
            {
                assert_fits_the_first_day(workspace_id, places.get(key)?, InPlace::Line(self.day)).await?;
            }
        }
        Ok(())
    }

    /// The count of the drawer, and the costs that it paid earlier that day.
    async fn drawer(
        &self,
        workspace_id: Uuid,
        shop: &Shop,
        start: Option<&Start>,
        places: &Places,
        again: Option<Again<'_>>,
    ) -> laravel::Result<CountedDrawer> {
        let Some(place_id) = shop.drawer_place_id else {
            let filled = [
                ("drawer_start", &self.drawer_start),
                ("drawer_now", &self.drawer_now),
                ("i_took", &self.i_took),
                ("stays_for_tomorrow", &self.stays_for_tomorrow),
            ];
            let blanks: Vec<NeedsBlank> = filled
                .into_iter()
                .filter(|(_, amount)| amount.is_some())
                .map(|(name, _)| NeedsBlank::new(name, "Leave this empty: this shop has no drawer."))
                .collect();
            return if blanks.is_empty() {
                Ok(CountedDrawer::default())
            } else {
                Err(Answer::NeedsBlank { blanks }.into())
            };
        };
        let Some(now) = self.drawer_now.clone() else {
            return Err(Answer::needs("drawer_now", "Count the drawer."));
        };
        if shop.box_place_id.is_none() && self.stays_for_tomorrow.as_ref().is_some_and(|stays| *stays < now) {
            return Err(Answer::needs(
                "stays_for_tomorrow",
                "This shop has no box at home. Leave this empty.",
            ));
        }
        let place = places.get(DRAWER)?;
        assert_fits_the_first_day(workspace_id, place, InPlace::Line(self.day)).await?;
        let stays = self.stays_for_tomorrow.clone();
        if let Some(Again { saved, earlier }) = again {
            let morning = saved.row.start_amount.clone().unwrap_or_default();
            return Ok(CountedDrawer {
                drawer: Some(Drawer { morning, now, stays }),
                saved_earlier: earlier
                    .iter()
                    .map(|cost| (cost.what.clone(), cost.amount.clone()))
                    .collect(),
                first_number: saved.first_number.clone(),
            });
        }
        let known = known_morning(workspace_id, shop.id, place_id, start, self.day).await?;
        let mut first_number = None;
        let morning = match (&self.drawer_start, known) {
            (None, Some(known)) => known,
            // Decided: a morning that is typed by hand is the first number of the drawer, so that its account holds what is
            // counted. A balance that no card wrote is taken to be that money already. The price: when it is another
            // amount, the account is wrong by the difference until the bookkeeper corrects it.
            (Some(typed), None) => {
                assert_can_be_the_first_number(workspace_id, shop.id, place, self.day).await?;
                let account = LineAccount::of_place(workspace_id, place).await?;
                let is_in_the_books = account.in_the_books_before(workspace_id, self.day).await?.is_some();
                first_number = (!is_in_the_books && !typed.is_zero()).then(|| typed.clone());
                typed.clone()
            }
            (Some(typed), Some(known)) if *typed == known => known,
            (Some(_), Some(known)) => {
                return Err(check_numbers(format!(
                    "The drawer began with {known}, by the numbers before this day. Write {known}, and also what was taken out or put in since."
                )));
            }
            (None, None) => {
                return Err(Answer::needs(
                    "drawer_start",
                    "Write what was in the drawer in the morning.",
                ));
            }
        };
        let day = self.day;
        let saved_earlier = db::query!(
            "SELECT c.what, m.amount FROM money_lines m
             JOIN costs c ON c.workspace_id = m.workspace_id AND c.id = m.cost_id
             WHERE m.workspace_id = {workspace_id} AND m.place_id = {place_id} AND m.day = {day}
               AND m.why = 'cost' AND m.state = 'counted'
             ORDER BY m.created_at, m.id"
        )
        .select_as()
        .await?;
        Ok(CountedDrawer {
            drawer: Some(Drawer { morning, now, stays }),
            saved_earlier,
            first_number,
        })
    }

    /// Decided: a day that is closed after a later one ends with what the later one began with, so that the drawer of the
    /// saved day stays right. The price is that the rest of a missing day goes to the box, or the later day is taken back.
    async fn assert_next_day_fits(&self, workspace_id: Uuid, shop: &Shop, drawer: &Drawer) -> laravel::Result<()> {
        let (shop_id, day) = (shop.id, self.day);
        let next: Option<(Date, Decimal)> = db::query!(
            "SELECT day, start_amount FROM shop_days
             WHERE workspace_id = {workspace_id} AND shop_id = {shop_id} AND state = 'saved' AND day > {day}
               AND start_amount IS NOT NULL
             ORDER BY day
             LIMIT 1"
        )
        .select_one_as()
        .await?;
        let (Some((next_day, morning)), Some(place_id)) = (next, shop.drawer_place_id) else {
            return Ok(());
        };
        let moved = moved_in_place(workspace_id, place_id, day_after(day), next_day).await?;
        let since: Decimal = moved.iter().map(|(_, amount)| amount).sum();
        let ends_with = (&morning - since).normalized();
        if *drawer.stays.as_ref().unwrap_or(&drawer.now) == ends_with {
            return Ok(());
        }
        let can_be_typed = shop.box_place_id.is_some() && ends_with <= drawer.now;
        Err(check_numbers(if can_be_typed {
            format!("Write {} as what stays for tomorrow.", grouped(&ends_with))
        } else {
            format!(
                "{next_day} is saved and began with {}. Check the count, or take {next_day} back first.",
                grouped(&morning)
            )
        }))
    }

    /// Decided: in one evening a person is in "not paid" or in "paid an old debt", never in both, because what somebody
    /// bought and paid on the same day is a normal sale. The price is that the person who closes works out the rest.
    pub(super) fn assert_nobody_is_in_both_lists(&self, people: &mut People) -> laravel::Result<()> {
        if self.not_paid.is_empty() || self.old_debts_paid.is_empty() {
            return Ok(());
        }
        let mut not_paid = BTreeSet::new();
        for line in &self.not_paid {
            not_paid.insert(people.find(&line.person)?.id);
        }
        for line in &self.old_debts_paid {
            let person = people.find(&line.person)?;
            if not_paid.contains(&person.id) {
                return Err(laravel::Error::msg(format!(
                    "{} is in 'not paid' and in 'paid an old debt' today. What they bought and paid today is a normal sale. Write only what they still owe, or only what they paid of their old debt.",
                    person.name
                )));
            }
        }
        Ok(())
    }

    /// Looks at every person who paid an old debt, by the table "An old debt that is paid" in
    /// docs/plans/blueprint/steps/step-1.md. It gives the debts from before that nobody wrote down yet. A line that is no
    /// old debt is taken out of `old_debts`. Its money is in the number of its place already, or else it is given back as
    /// a sale that was paid into that place.
    async fn owed_from_before(
        &self,
        workspace_id: Uuid,
        old_debts: &mut Vec<PlannedDebt>,
        said: &[Said],
        again: Option<Again<'_>>,
    ) -> laravel::Result<(Vec<(Person, Decimal)>, Vec<Said>)> {
        if old_debts.is_empty() {
            return Ok((Vec::new(), Vec::new()));
        }
        let mut paid: Vec<(Person, Decimal)> = Vec::new();
        for debt in old_debts.iter() {
            match paid.iter_mut().find(|(person, _)| person.id == debt.person.id) {
                Some((_, sum)) => *sum += &debt.amount,
                None => paid.push((debt.person.clone(), debt.amount.clone())),
            }
        }
        // Decided: the closing does not look at balances from an import or a journal, because a sum does not say which debts
        // it holds. The price: if an import already holds this debt, the account of what people owe us and the owner's
        // capital are too high by it until the bookkeeper corrects it.
        let mut from_before = Vec::new();
        let mut no_debts = BTreeSet::new();
        for (person, paid) in paid {
            // Decided: a debt from before that the day wrote follows its payment, and the debts of other days stay as they are,
            // because the day said that this money pays the old debt. The price is that it never pays a newer one.
            if let Some(Again { saved, .. }) = again {
                if saved.debts.iter().any(|debt| debt.person_id == person.id) {
                    from_before.push((person, paid));
                    continue;
                }
                if saved.paid_by(person.id) == paid {
                    continue;
                }
            }
            let without = again.map_or(Without::Nothing, |again| Without::Day(again.saved.row.id));
            let moves = debt_moves(workspace_id, person.id, without).await?;
            let owed = least_owed_from(self.day, &moves);
            if owed >= paid {
                continue;
            }
            if owed > Decimal::from(0) {
                let has_the_most = again.is_some_and(|again| again.saved.paid_by(person.id) == owed);
                let (owed, paid) = (owed.normalized(), paid.normalized());
                let too_much = format!("{} owes {owed} and can not pay {paid}.", person.name);
                return Err(check_numbers(if has_the_most {
                    format!("{too_much} The rest is a sale of today.")
                } else {
                    format!("{too_much} Write at most {owed}: the rest is a sale of today.")
                }));
            }
            match self.owed_before.get(&person.key()) {
                None => {
                    return Err(Answer::asks(Question::OwedBefore {
                        words: format!("Did {} owe this from before?", person.name),
                        person: person.key(),
                    }));
                }
                Some(true) => from_before.push((person, paid)),
                Some(false) => {
                    no_debts.insert(person.id);
                }
            }
        }
        let no_debts: Vec<PlannedDebt> = old_debts
            .extract_if(.., |debt| no_debts.contains(&debt.person.id))
            .collect();
        let has_its_own_number = |place: &str| place == DRAWER || said.iter().any(|said| said.place == place);
        let paid_into = no_debts
            .into_iter()
            .filter(|debt| !has_its_own_number(&debt.place))
            .map(|debt| Said {
                place: debt.place,
                amount: debt.amount,
            });
        Ok((from_before, paid_into.collect()))
    }

    /// Decided: the answer to the gap is a few words, which stay with the day, because a yes alone would explain nothing
    /// later. The price is that the person types a word. A smaller gap is shown and needs none (BP-15).
    fn answer_about_the_gap(&self, sum: &Sum, again: Option<Again<'_>>) -> laravel::Result<Option<String>> {
        let Some(gap) = sum.gap.as_ref().filter(|_| sum.asks_about_the_gap()) else {
            return Ok(None);
        };
        if let Some(Again { saved, .. }) = again
            && saved.row.gap == sum.gap
            && saved.row.gap_answer.is_some()
        {
            return Ok(saved.row.gap_answer.clone());
        }
        let answer = Kind::Words { longest: 120 }
            .check(&json!(self.gap_answer))
            .map_err(|why| Answer::needs("gap", why))?;
        if let Some(Filled::Words(words)) = answer {
            return Ok(Some(words));
        }
        let side = if *gap > Decimal::from(0) { "missing" } else { "too much" };
        Err(Answer::asks(Question::Gap {
            words: format!(
                "The money says {} and the other number says {}: {} is {side}. What happened?",
                sum.from_the_money.normalized(),
                sum.sold.normalized(),
                gap.abs().normalized(),
            ),
        }))
    }
}

/// An amount with a comma for each thousand.
fn grouped(amount: &Decimal) -> String {
    let amount = amount.normalized().to_string();
    let whole = amount.split('.').next().unwrap_or_default().len();
    let mut grouped = String::new();
    for (position, sign) in amount.chars().enumerate() {
        if position > 0 && position < whole && (whole - position).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(sign);
    }
    grouped
}

fn day_after(day: Date) -> Date {
    day.tomorrow().unwrap_or(day)
}

/// Why a morning after `open_day` can not be known, and what a person can do about it.
fn below_zero(open_day: Date, closed: Option<Date>) -> String {
    match closed {
        Some(closed) if open_day <= closed => format!(
            "On {open_day} more was paid from the drawer than was in it, and the books are closed until {closed}. Take that cost back, or open the books and close that day."
        ),
        Some(_) | None => {
            format!("Close {open_day} first. More was paid from the drawer that day than was in it.")
        }
    }
}

/// What the drawer held on the morning of `day`, by what is saved: what the last saved day left in it, or else its first
/// number, and what a cost took out since. Nothing when neither is known.
///
/// Decided: a morning is never below zero, so a day whose costs took more than the drawer had is closed first, because
/// only its count says what came in. The price is that such a day can not be left open.
async fn known_morning(
    workspace_id: Uuid,
    shop_id: Uuid,
    place_id: Uuid,
    start: Option<&Start>,
    day: Date,
) -> laravel::Result<Option<Decimal>> {
    let last: Option<(Date, Decimal)> = db::query!(
        "SELECT day, COALESCE(stays_for_tomorrow, counted_amount) FROM shop_days
         WHERE workspace_id = {workspace_id} AND shop_id = {shop_id} AND state = 'saved' AND day < {day}
           AND counted_amount IS NOT NULL
         ORDER BY day DESC
         LIMIT 1"
    )
    .select_one_as()
    .await?;
    let known = match last {
        Some((last_day, left)) => Some((day_after(last_day), left)),
        None => start.and_then(|start| Some((start.first_day, start.amount_in(place_id)?))),
    };
    let Some((from, mut amount)) = known else {
        return Ok(None);
    };
    for (open_day, moved) in moved_in_place(workspace_id, place_id, from, day).await? {
        amount += moved;
        if amount < Decimal::from(0) {
            let closed = PeriodCloseService::closed_through(workspace_id).await?;
            return Err(laravel::Error::msg(below_zero(open_day, closed)));
        }
    }
    Ok(Some(amount.normalized()))
}

struct DayLine {
    part: &'static str,
    account: LineAccount,
    /// The row that says what this line is, when the row does not hold its account.
    row: Option<Uuid>,
    person: Option<Person>,
    amount: Decimal,
    /// The date and the tax day of its entry, when that is not written on the day that is closed.
    on_another_day: Option<(Date, Option<Date>)>,
}

impl DayLine {
    fn shown(&self) -> Value {
        let mut shown = self.account.shown(self.part, self.person.as_ref(), &self.amount);
        if let Some((day, tax_day)) = self.on_another_day {
            shown["day"] = json!(day);
            shown["tax_day"] = json!(tax_day);
        }
        shown
    }
}

pub(crate) struct DayPlan {
    pub(super) shop: Shop,
    day: Date,
    pub(super) currency: String,
    income: Account,
    places: Places,
    pub(super) people: People,
    drawer: Option<Drawer>,
    saved_earlier: Vec<(String, Decimal)>,
    first_number: Option<Decimal>,
    told: Told,
    owed_from_before: Vec<(Person, Decimal)>,
    debt_day: DebtDay,
    i_took: Decimal,
    said_total: Option<Decimal>,
    paid_into: Vec<Said>,
    sum: Sum,
    gap_answer: Option<String>,
    open_days_before: Vec<Date>,
    lines: Vec<DayLine>,
    /// The lines that come once at most.
    single: SingleLines,
    /// The accounts that the saved day has already.
    pub(super) kept_accounts: Vec<Uuid>,
    /// The total that a fix writes again.
    replaces_total: Option<Uuid>,
    /// The debts from before that a fix leaves as they are.
    pub(super) kept_debts: Vec<SavedDebt>,
}

/// The day that is being saved, for its rows.
pub(super) struct DayRow {
    pub id: Uuid,
    pub version: i32,
}

/// The row of a debt from before.
pub(super) struct DebtFromBefore {
    id: Uuid,
    name: String,
}

const FIRST_VERSION: i32 = 1;

/// What an entry of a day is about.
pub(super) enum OfTheDay<'a> {
    Evening { shop: &'a str },
    DebtFromBefore { person: &'a str },
    Cost { what: &'a str },
}

/// The words of an entry, the same for a closing, a fix and an Undo that posts it again.
pub(super) fn words_of(entry: OfTheDay<'_>) -> String {
    match entry {
        OfTheDay::Evening { shop } => format!("The day of {shop}"),
        OfTheDay::DebtFromBefore { person } => format!("{person} owed this from before"),
        OfTheDay::Cost { what } => what.into(),
    }
}

pub(super) fn day_record(id: Uuid, day: Date, shop: &str) -> Record<'static> {
    Record {
        kind: "shop_day",
        id,
        day,
        entry_day: None,
        words: words_of(OfTheDay::Evening { shop }),
        keeps: &[],
    }
}

pub(super) fn debt_record(id: Uuid, day: Date, person: &str) -> Record<'static> {
    Record {
        kind: "sale",
        id,
        day,
        entry_day: None,
        words: words_of(OfTheDay::DebtFromBefore { person }),
        keeps: &[],
    }
}

/// Money that moved, for one row.
struct Moved<'a> {
    id: Uuid,
    place: &'a str,
    direction: &'static str,
    amount: &'a Decimal,
    why: &'static str,
    came_from: &'static str,
    person: Option<Uuid>,
    cost_id: Option<Uuid>,
    sale_id: Option<Uuid>,
}

impl<'a> Moved<'a> {
    fn into(place: &'a str, amount: &'a Decimal, why: &'static str) -> Self {
        Self {
            id: str::uuid(),
            place,
            direction: "in",
            amount,
            why,
            came_from: "boxes",
            person: None,
            cost_id: None,
            sale_id: None,
        }
    }

    fn out_of(place: &'a str, amount: &'a Decimal, why: &'static str) -> Self {
        Self {
            direction: "out",
            ..Self::into(place, amount, why)
        }
    }
}

impl DayPlan {
    async fn door_line(&self, workspace_id: Uuid, line: &DayLine) -> laravel::Result<DoorLine> {
        Ok(self.line_on(line.account.find_or_make(workspace_id).await?, line))
    }

    fn line_on(&self, account_id: Uuid, line: &DayLine) -> DoorLine {
        DoorLine {
            account_id,
            party_id: line.person.as_ref().map(|person| person.id),
            tax_code_id: None,
            location_id: Some(self.shop.dimension_id),
            amount: line.amount.clone(),
        }
    }

    async fn write_money_line(&self, save: &Save, day: &DayRow, moved: Moved<'_>) -> laravel::Result<()> {
        if moved.amount.is_zero() {
            return Ok(());
        }
        let &Save {
            workspace_id,
            actor_user_id,
            receipt_id,
        } = save;
        let Moved {
            id,
            place,
            direction,
            amount,
            why,
            came_from,
            person,
            cost_id,
            sale_id,
        } = moved;
        let (place_id, shop_id, shop_day_id, date) = (self.places.get(place)?.id, self.shop.id, day.id, self.day);
        db::query!(
            "INSERT INTO money_lines (
                 id, workspace_id, group_id, day, shop_id, shop_day_id, place_id, direction, amount, why, person_id,
                 cost_id, sale_id, came_from, created_by
             )
             VALUES (
                 {id}, {workspace_id}, {receipt_id}, {date}, {shop_id}, {shop_day_id}, {place_id}, {direction}, {amount},
                 {why}, {person}, {cost_id}, {sale_id}, {came_from}, {actor_user_id}
             )"
        )
        .insert()
        .await?;
        Ok(())
    }

    /// The total of the day, and inside it what is not paid yet. Gives the ID of the total.
    async fn write_sales(&self, save: &Save, day: &DayRow) -> laravel::Result<Uuid> {
        let &Save {
            workspace_id,
            actor_user_id,
            ..
        } = save;
        let (shop_id, shop_day_id, date, currency) = (self.shop.id, day.id, self.day, &self.currency);
        let (income_account_id, income_category, vat_class) = (
            self.income.id,
            &self.income.bir_income_category,
            &self.income.vat_classification,
        );
        let (total_id, sold, replaces) = (str::uuid(), &self.sum.sold, self.replaces_total);
        db::query!(
            "INSERT INTO sales (
                 id, workspace_id, shop_id, shop_day_id, kind, day, total, currency, income_account_id, income_category,
                 vat_class, rev, replaces_id, created_by
             )
             VALUES (
                 {total_id}, {workspace_id}, {shop_id}, {shop_day_id}, 'day_total', {date}, {sold}, {currency},
                 {income_account_id}, {income_category}, {vat_class},
                 COALESCE((SELECT rev + 1 FROM sales WHERE workspace_id = {workspace_id} AND id = {replaces}), 1),
                 {replaces}, {actor_user_id}
             )"
        )
        .insert()
        .await?;
        for PlannedNotPaid {
            line,
            booked,
            person,
            amount,
        } in &self.told.not_paid
        {
            let (id, person_id) = (booked.row, person.id);
            db::query!(
                "INSERT INTO sales (
                     id, workspace_id, shop_id, shop_day_id, kind, day, total, currency, person_id, inside_sale_id,
                     income_account_id, income_category, vat_class, rev, replaces_id, created_by
                 )
                 VALUES (
                     {id}, {workspace_id}, {shop_id}, {shop_day_id}, 'unpaid', {date}, {amount}, {currency},
                     {person_id}, {total_id}, {income_account_id}, {income_category}, {vat_class},
                     COALESCE((SELECT rev + 1 FROM sales WHERE workspace_id = {workspace_id} AND id = {line}), 1),
                     {line}, {actor_user_id}
                 )"
            )
            .insert()
            .await?;
        }
        Ok(total_id)
    }

    async fn write_debts_from_before(&self, save: &Save, day: &DayRow) -> laravel::Result<Vec<DebtFromBefore>> {
        let &Save {
            workspace_id,
            actor_user_id,
            ..
        } = save;
        let (shop_id, shop_day_id, currency) = (self.shop.id, day.id, &self.currency);
        let mut written = Vec::new();
        let first_day = self.debt_day.first_day;
        for (person, amount) in &self.owed_from_before {
            let (id, person_id) = (str::uuid(), person.id);
            db::query!(
                "INSERT INTO sales (
                     id, workspace_id, shop_id, shop_day_id, kind, day, total, currency, person_id, created_by
                 )
                 VALUES (
                     {id}, {workspace_id}, {shop_id}, {shop_day_id}, 'old_debt', {first_day}, {amount}, {currency},
                     {person_id}, {actor_user_id}
                 )"
            )
            .insert()
            .await?;
            written.push(DebtFromBefore {
                id,
                name: person.name.clone(),
            });
        }
        Ok(written)
    }

    /// The words of its costs that the app has to ask about.
    pub(super) fn unknown_words(&self) -> impl Iterator<Item = &UnknownWord> {
        self.told.costs.iter().filter_map(|cost| cost.unknown.as_ref())
    }

    async fn write_costs(&self, save: &Save, day: &DayRow) -> laravel::Result<()> {
        let &Save {
            workspace_id,
            actor_user_id,
            ..
        } = save;
        let (shop_id, shop_day_id, date, currency) = (self.shop.id, day.id, self.day, &self.currency);
        for cost in &self.told.costs {
            let (id, account_id, person_id) = (
                str::uuid(),
                cost.account.id,
                cost.person.as_ref().map(|person| person.id),
            );
            let (what, amount, line) = (&cost.what, &cost.amount, cost.line);
            db::query!(
                "INSERT INTO costs (
                     id, workspace_id, shop_id, shop_day_id, day, person_id, what, account_id, total, currency, rev,
                     replaces_id, created_by
                 )
                 VALUES (
                     {id}, {workspace_id}, {shop_id}, {shop_day_id}, {date}, {person_id}, {what}, {account_id},
                     {amount}, {currency},
                     COALESCE((SELECT rev + 1 FROM costs WHERE workspace_id = {workspace_id} AND id = {line}), 1),
                     {line}, {actor_user_id}
                 )"
            )
            .insert()
            .await?;
            let paid = Moved {
                person: person_id,
                cost_id: Some(id),
                ..Moved::out_of(&cost.from, amount, "cost")
            };
            self.write_money_line(save, day, paid).await?;
        }
        Ok(())
    }

    async fn write_money(&self, save: &Save, day: &DayRow, total_id: Uuid) -> laravel::Result<()> {
        if let Some(amount) = &self.first_number {
            let first = Moved {
                id: self.single.start.row,
                came_from: "start",
                ..Moved::into(DRAWER, amount, "start")
            };
            self.write_money_line(save, day, first).await?;
        }
        for sold in self.sum.sold_at.iter().chain(&self.paid_into) {
            let sale = Moved {
                sale_id: Some(total_id),
                ..Moved::into(&sold.place, &sold.amount, "sale")
            };
            self.write_money_line(save, day, sale).await?;
        }
        let took = Moved {
            id: self.single.took.row,
            ..Moved::out_of(DRAWER, &self.i_took, "owner_took")
        };
        self.write_money_line(save, day, took).await?;
        for debt in &self.told.old_debts {
            let paid = Moved {
                id: debt.booked.row,
                person: Some(debt.person.id),
                ..Moved::into(&debt.place, &debt.amount, "old_debt")
            };
            self.write_money_line(save, day, paid).await?;
        }
        for money in &self.told.other_in {
            let came_in = Moved {
                id: money.booked.row,
                person: money.person.as_ref().map(|person| person.id),
                ..Moved::into(&money.place, &money.amount, money.why())
            };
            self.write_money_line(save, day, came_in).await?;
        }
        if let Some(Drawer {
            now,
            stays: Some(stays),
            ..
        }) = &self.drawer
        {
            let rest = now - stays;
            self.write_money_line(save, day, Moved::out_of(DRAWER, &rest, "moved"))
                .await?;
            self.write_money_line(save, day, Moved::into(BOX_AT_HOME, &rest, "moved"))
                .await?;
        }
        Ok(())
    }

    /// Every row of the evening. It gives the debts from before, whose entries are their own.
    pub(super) async fn write_rows(&self, save: &Save, day: &DayRow) -> laravel::Result<Vec<DebtFromBefore>> {
        let used = self.lines.iter().filter_map(|line| line.person.as_ref());
        self.people
            .add(save.workspace_id, &used.map(|person| person.id).collect())
            .await?;
        let total_id = self.write_sales(save, day).await?;
        let debts = self.write_debts_from_before(save, day).await?;
        self.write_costs(save, day).await?;
        self.write_money(save, day, total_id).await?;
        self.write_day(save, day).await?;
        Ok(debts)
    }

    /// The account of each line whose row does not hold it, for the record of the day.
    ///
    /// Decided: the receipt says which account each row has, because two lines of one person can have the same amount in
    /// the entry. The price is that a day without this list takes the accounts of today when it is fixed.
    pub(super) async fn accounts_of_rows(&self, workspace_id: Uuid, day: &DayRow) -> laravel::Result<Vec<Value>> {
        let mut accounts = Vec::new();
        for line in &self.lines {
            let Some(row) = line.row else {
                continue;
            };
            let row = if row == self.single.gap.row { day.id } else { row };
            accounts.push(json!({ "row": row, "account": line.account.find_or_make(workspace_id).await? }));
        }
        Ok(accounts)
    }

    /// The parts of the day for its entries.
    pub(super) async fn parts(&self, workspace_id: Uuid) -> laravel::Result<Vec<Part>> {
        let mut lines = Vec::new();
        for line in self.lines.iter().filter(|line| line.part != OLD_DEBT) {
            lines.push((line.part.to_string(), self.door_line(workspace_id, line).await?));
        }
        Ok(books::in_parts(lines))
    }

    /// What `books::show` would post for the day and for its new debts from before, each line with its account. An
    /// account that is not made yet has its name and no ID.
    pub(super) async fn planned_lines(
        &self,
        workspace_id: Uuid,
        record: &Record<'_>,
    ) -> laravel::Result<Vec<(PlannedLine, CostAccount)>> {
        // Each account that is not made yet stands for itself, so that lines of two of them are never added up.
        let mut not_made: BTreeMap<&str, Uuid> = BTreeMap::new();
        for line in self.lines.iter().filter(|line| line.account.id().is_none()) {
            not_made.entry(line.account.name()).or_insert_with(str::uuid);
        }
        let planned_line = |line: &DayLine| {
            let account_id = line.account.id().unwrap_or_else(|| not_made[line.account.name()]);
            (line.part.to_string(), self.line_on(account_id, line))
        };
        let lines = self.lines.iter().filter(|line| line.part != OLD_DEBT).map(planned_line);
        let mut planned = books::planned_lines(workspace_id, record, books::in_parts(lines)).await?;
        for two_lines in self.old_debt_lines().chunks(2) {
            let lines = two_lines.iter().map(|line| planned_line(line));
            // The row of the debt is not there yet, so nothing stands for it.
            let record = Record {
                entry_day: Some(self.debt_day.entry_day),
                keeps: &self.kept_accounts,
                ..debt_record(Uuid::nil(), self.debt_day.first_day, "")
            };
            planned.extend(books::planned_lines(workspace_id, &record, books::in_parts(lines)).await?);
        }
        let mut lines = Vec::new();
        for line in planned {
            match not_made.iter().find(|(_, id)| **id == line.account_id) {
                Some((name, _)) => {
                    let account = CostAccount {
                        id: Uuid::nil(),
                        account_number: String::new(),
                        name: (*name).to_string(),
                    };
                    lines.push((line, account));
                }
                None => lines.extend(with_accounts(workspace_id, vec![line]).await?),
            }
        }
        Ok(lines)
    }

    /// Two for each debt, in the order of the debts.
    fn old_debt_lines(&self) -> Vec<&DayLine> {
        self.lines.iter().filter(|line| line.part == OLD_DEBT).collect()
    }

    /// Posts the entry of each debt from before, and gives their records.
    pub(super) async fn post_debts(&self, save: &Save, debts: &[DebtFromBefore]) -> laravel::Result<Vec<Value>> {
        let &Save {
            workspace_id,
            actor_user_id,
            receipt_id,
        } = save;
        let mut records = Vec::new();
        for (debt, two_lines) in debts.iter().zip(self.old_debt_lines().chunks(2)) {
            let mut lines = Vec::new();
            for line in two_lines {
                lines.push(self.door_line(workspace_id, line).await?);
            }
            let part = Part {
                name: OLD_DEBT.into(),
                lines,
                entry_day: None,
            };
            let record = Record {
                entry_day: Some(self.debt_day.entry_day),
                keeps: &self.kept_accounts,
                ..debt_record(debt.id, self.debt_day.first_day, &debt.name)
            };
            let entries = books::show(
                workspace_id,
                actor_user_id,
                receipt_id,
                &record,
                FIRST_VERSION,
                vec![part],
            )
            .await?;
            records.push(json!({
                "type": "sale", "id": debt.id, "version": FIRST_VERSION, "entries": entries.len(),
            }));
        }
        Ok(records)
    }

    /// The evening in simple numbers, with the costs that the drawer paid before the closing.
    pub(super) fn numbers(&self, earlier: &[EarlierCost]) -> laravel::Result<DayNumbers> {
        let named = |person: &Person| Named {
            id: (!person.is_new).then_some(person.id),
            name: person.name.clone(),
        };
        let place = |key: &str| -> laravel::Result<Named> {
            let place = self.places.get(key)?;
            Ok(Named {
                id: Some(place.id),
                name: place.name.clone(),
            })
        };
        let mut costs = Vec::new();
        for cost in earlier {
            costs.push(PaidNumber {
                line: Some(cost.id),
                what: cost.what.clone(),
                amount: cost.amount.normalized(),
                person: cost.person.as_ref().map(named),
                place: place(DRAWER)?,
                was_saved_before: true,
            });
        }
        for cost in &self.told.costs {
            costs.push(PaidNumber {
                line: cost.line,
                what: cost.what.clone(),
                amount: cost.amount.normalized(),
                person: cost.person.as_ref().map(named),
                place: place(&cost.from)?,
                was_saved_before: false,
            });
        }
        let at_places = |said: &[Said]| {
            said.iter()
                .map(|said| {
                    Ok(PlaceNumber {
                        place: place(&said.place)?,
                        amount: said.amount.normalized(),
                    })
                })
                .collect::<laravel::Result<Vec<_>>>()
        };
        let mut old_debts_paid = Vec::new();
        for debt in &self.told.old_debts {
            old_debts_paid.push(Numbered {
                line: debt.line,
                why: None,
                person: Some(named(&debt.person)),
                amount: debt.amount.normalized(),
                place: Some(place(&debt.place)?),
            });
        }
        let mut money_in_no_sale = Vec::new();
        for money in &self.told.other_in {
            money_in_no_sale.push(Numbered {
                line: money.line,
                why: Some(money.why()),
                person: money.person.as_ref().map(named),
                amount: money.amount.normalized(),
                place: Some(place(&money.place)?),
            });
        }
        let not_paid = self.told.not_paid.iter().map(|sale| Numbered {
            line: sale.line,
            why: None,
            person: Some(named(&sale.person)),
            amount: sale.amount.normalized(),
            place: None,
        });
        let numbers = DayNumbers {
            sold: self.sum.sold.normalized(),
            paid_out: Decimal::default(),
            i_took: self.i_took.normalized(),
            drawer_now: self.drawer.as_ref().map(|drawer| drawer.now.normalized()),
            stays_for_tomorrow: self.stays().map(Decimal::normalized),
            to_box: None,
            said_total: self.said_total.as_ref().map(Decimal::normalized),
            gap: self.sum.gap.as_ref().map(Decimal::normalized),
            gap_answer: self.gap_answer.clone(),
            costs,
            wallet_in: at_places(&self.told.said)?,
            paid_into: at_places(&self.paid_into)?,
            not_paid: not_paid.collect(),
            old_debts_paid,
            money_in_no_sale,
        };
        Ok(numbers.with_sums())
    }

    /// What is in the drawer for tomorrow.
    pub(super) fn stays(&self) -> Option<&Decimal> {
        let drawer = self.drawer.as_ref()?;
        Some(drawer.stays.as_ref().unwrap_or(&drawer.now))
    }

    /// What people owe more by this evening, or less. A debt from before that stands already is not in it.
    pub(super) fn debt_moves(&self) -> Vec<(Uuid, Date, Decimal)> {
        let not_paid = self.told.not_paid.iter();
        let not_paid = not_paid.map(|sale| (sale.person.id, self.day, sale.amount.clone()));
        let from_before = self.owed_from_before.iter();
        let from_before = from_before.map(|(person, amount)| (person.id, self.debt_day.first_day, amount.clone()));
        let paid = self.told.old_debts.iter();
        let paid = paid.map(|debt| (debt.person.id, self.day, -&debt.amount));
        not_paid.chain(from_before).chain(paid).collect()
    }

    /// The numbers that were said for the places, for the record of a fix.
    pub(super) fn wallet_in(&self) -> laravel::Result<Vec<Value>> {
        let said = self.told.said.iter();
        said.map(|said| Ok(json!({ "place": self.places.get(&said.place)?.id, "amount": said.amount.normalized() })))
            .collect()
    }

    async fn write_day(&self, save: &Save, day: &DayRow) -> laravel::Result<()> {
        let (workspace_id, actor_user_id, id, version) = (save.workspace_id, save.actor_user_id, day.id, day.version);
        let drawer = self.drawer.as_ref();
        let (morning, now) = (drawer.map(|drawer| &drawer.morning), drawer.map(|drawer| &drawer.now));
        let stays = drawer.and_then(|drawer| drawer.stays.as_ref());
        let (should_be, said_total, gap, gap_answer) =
            (&self.sum.should_be, &self.said_total, &self.sum.gap, &self.gap_answer);
        let saved_at = laravel::now().timestamp();
        db::query!(
            "UPDATE shop_days
             SET state = 'saved', start_amount = {morning}, counted_amount = {now}, should_be = {should_be},
                 said_total = {said_total}, gap = {gap}, gap_answer = {gap_answer}, stays_for_tomorrow = {stays},
                 saved_by = {actor_user_id}, saved_at = {saved_at}, rev = {version}, updated_at = now()
             WHERE workspace_id = {workspace_id} AND id = {id}"
        )
        .update()
        .await?;
        Ok(())
    }
}

impl Plan for DayPlan {
    fn shown(&self) -> Value {
        let lines: Vec<Value> = self.lines.iter().map(DayLine::shown).collect();
        let saved_earlier: Vec<Value> = self
            .saved_earlier
            .iter()
            .map(|(what, amount)| json!({ "what": what, "amount": amount.normalized() }))
            .collect();
        let normalized = |amount: &Decimal| amount.normalized();
        json!({
            "open_days_before": self.open_days_before,
            "day": self.day,
            "currency": self.currency,
            "sold": self.sum.sold.normalized(),
            "from_the_money": self.sum.from_the_money.normalized(),
            "gap": self.sum.gap.as_ref().map(normalized),
            "it_fits": self.sum.gap.as_ref().map(Decimal::is_zero),
            "drawer_start": self.drawer.as_ref().map(|drawer| drawer.morning.normalized()),
            "saved_earlier": saved_earlier,
            "lines": lines,
        })
    }

    /// Every entry of a closing is on a day that is open, so nothing is asked.
    fn closed_month(&self) -> Option<String> {
        None
    }

    async fn write(self, save: &Save) -> laravel::Result<Written> {
        let &Save {
            workspace_id,
            actor_user_id,
            receipt_id,
        } = save;
        let (shop_id, date) = (self.shop.id, self.day);
        let (id, rev): (Uuid, i32) = db::query!(
            "SELECT id, rev FROM shop_days
             WHERE workspace_id = {workspace_id} AND shop_id = {shop_id} AND day = {date}"
        )
        .select_one_as()
        .await?
        .ok_or_else(|| laravel::Error::msg("The row of this day is gone"))?;
        let day = DayRow { id, version: rev + 1 };

        let debts = self.write_rows(save, &day).await?;
        let record = day_record(day.id, self.day, &self.shop.name);
        let parts = self.parts(workspace_id).await?;
        let entries = books::show(workspace_id, actor_user_id, receipt_id, &record, day.version, parts).await?;
        let mut records = vec![json!({
            "type": "shop_day", "id": day.id, "version": day.version, "entries": entries.len(),
            "accounts": self.accounts_of_rows(workspace_id, &day).await?,
        })];
        records.extend(self.post_debts(save, &debts).await?);
        ask_about(workspace_id, self.unknown_words()).await?;
        close_question(save, shop_id, self.day).await?;
        Ok(Written {
            before: None,
            records: json!(records),
            undoes: None,
        })
    }
}

/// A saved day that can be taken back, with the debts from before that it wrote down.
pub(super) struct StandingDay {
    pub what: String,
    shop: String,
    pub day: Date,
    pub currency: String,
    id: Uuid,
    shop_id: Uuid,
    version: i32,
    debts: Vec<StandingDebt>,
}

#[derive(db::FromRow)]
struct StandingDebt {
    id: Uuid,
    day: Date,
    person: String,
    rev: i32,
}

/// The row of a saved day for the receipt of what changes it.
pub(super) fn as_it_was(saved: &ShopDay, version: i32) -> Value {
    let plain = |amount: &Option<Decimal>| amount.as_ref().map(Decimal::normalized);
    json!({
        "state": saved.state,
        "version": version,
        "start_amount": plain(&saved.start_amount),
        "counted_amount": plain(&saved.counted_amount),
        "should_be": plain(&saved.should_be),
        "said_total": plain(&saved.said_total),
        "gap": plain(&saved.gap),
        "gap_answer": saved.gap_answer,
        "stays_for_tomorrow": plain(&saved.stays_for_tomorrow),
        "saved_by": saved.saved_by,
        "saved_at": saved.saved_at,
    })
}

/// Makes every other save of this day wait until the transaction ends, and every closing of its shop.
pub(super) async fn hold_saved(workspace_id: Uuid, receipt: &Receipt) -> laravel::Result<()> {
    let saved = saved_record(receipt)?;
    let id = saved.id;
    let day: Option<(Uuid, Date)> =
        db::query!("SELECT shop_id, day FROM shop_days WHERE workspace_id = {workspace_id} AND id = {id}")
            .select_one_as()
            .await?;
    if let Some((shop_id, day)) = day {
        evening::hold_day(workspace_id, shop_id, day).await?;
        evening::hold_shop(workspace_id, shop_id).await?;
    }
    evening::hold_books(workspace_id, []).await
}

impl StandingDay {
    /// Decided: days are taken back from the last one, because each morning stands on the evening before. The price is
    /// that an old day needs the later ones closed again.
    pub async fn of(workspace_id: Uuid, receipt: &Receipt) -> laravel::Result<Self> {
        let saved = saved_record(receipt)?;
        let id = saved.id;
        let row: Option<(Uuid, String, Date, String, i32)> = db::query!(
            "SELECT s.id, s.name, d.day, d.state, d.rev FROM shop_days d
             JOIN shops s ON s.workspace_id = d.workspace_id AND s.id = d.shop_id
             WHERE d.workspace_id = {workspace_id} AND d.id = {id}"
        )
        .select_one_as()
        .await?;
        let (shop_id, shop, day, state, rev) =
            row.ok_or_else(|| laravel::Error::msg("The day of this receipt is gone"))?;
        let counts = version_that_counts(workspace_id, "shop_day", id, rev).await?;
        if state != "saved" || counts != saved.version {
            return Err(laravel::Error::msg(
                "Something newer changed this day. Take that back first.",
            ));
        }
        evening::assert_can_be_written_again(workspace_id, day, "this day").await?;
        let later: Option<Option<Date>> = db::query!(
            "SELECT MAX(day) FROM shop_days
             WHERE workspace_id = {workspace_id} AND shop_id = {shop_id} AND state = 'saved' AND day > {day}"
        )
        .scalar()
        .await?;
        if let Some(later) = later.flatten() {
            return Err(laravel::Error::msg(format!(
                "{later} is saved after this day. Take that day back first."
            )));
        }
        let people: Vec<Uuid> = db::query!(
            "SELECT DISTINCT person_id FROM sales
             WHERE workspace_id = {workspace_id} AND shop_day_id = {id} AND state = 'counted' AND person_id IS NOT NULL"
        )
        .select_as()
        .await?;
        let people = people.into_iter().collect();
        assert_nobody_paid_too_much(workspace_id, &people, Without::Day(id), &[]).await?;

        let debts = db::query!(
            "SELECT s.id, s.day, p.name AS person, s.rev FROM sales s
             JOIN parties p ON p.workspace_id = s.workspace_id AND p.id = s.person_id
             WHERE s.workspace_id = {workspace_id} AND s.shop_day_id = {id} AND s.kind = 'old_debt'
               AND s.state = 'counted'
             ORDER BY s.id"
        )
        .select_as()
        .await?;
        let (currency, _) = evening::business(workspace_id).await?;
        Ok(Self {
            what: words_of(OfTheDay::Evening { shop: &shop }),
            shop,
            day,
            currency,
            id,
            shop_id,
            version: rev,
            debts,
        })
    }

    /// The day first, and then each debt from before.
    pub fn records(&self) -> Vec<Record<'_>> {
        let day = day_record(self.id, self.day, &self.shop);
        let debts = self
            .debts
            .iter()
            .map(|debt| debt_record(debt.id, debt.day, &debt.person));
        std::iter::once(day).chain(debts).collect()
    }

    /// Marks everything that was saved with the day, takes its entries back, and opens the day. A cost that was saved
    /// earlier that day stays.
    pub async fn take_back(self, save: &Save, undoes: Uuid) -> laravel::Result<Written> {
        let &Save {
            workspace_id,
            actor_user_id,
            receipt_id,
        } = save;
        let (id, version) = (self.id, self.version + 1);
        let saved = evening::saved_day(workspace_id, self.shop_id, self.day)
            .await?
            .ok_or_else(|| laravel::Error::msg("The day of this receipt is gone"))?;
        db::query!(
            "UPDATE sales SET state = 'taken_back', rev = rev + 1, updated_at = now()
             WHERE workspace_id = {workspace_id} AND shop_day_id = {id} AND state = 'counted'"
        )
        .update()
        .await?;
        db::query!(
            "UPDATE costs SET state = 'taken_back', rev = rev + 1, updated_at = now()
             WHERE workspace_id = {workspace_id} AND shop_day_id = {id} AND state = 'counted'"
        )
        .update()
        .await?;
        db::query!(
            "UPDATE money_lines SET state = 'taken_back', updated_at = now()
             WHERE workspace_id = {workspace_id} AND shop_day_id = {id} AND state = 'counted'"
        )
        .update()
        .await?;
        db::query!(
            "UPDATE shop_days
             SET state = 'open', start_amount = NULL, counted_amount = NULL, should_be = NULL, said_total = NULL,
                 gap = NULL, gap_answer = NULL, stays_for_tomorrow = NULL, saved_by = NULL, saved_at = NULL,
                 rev = {version}, updated_at = now()
             WHERE workspace_id = {workspace_id} AND id = {id}"
        )
        .update()
        .await?;
        let versions = std::iter::once(version).chain(self.debts.iter().map(|debt| debt.rev + 1));
        let mut records = Vec::new();
        let standing = self.records();
        books::hold_entries(workspace_id, &standing).await?;
        for (record, version) in standing.iter().zip(versions) {
            let entries = books::show(workspace_id, actor_user_id, receipt_id, record, version, Vec::new()).await?;
            records.push(json!({
                "type": record.kind, "id": record.id, "version": version, "entries": entries.len(),
            }));
        }
        Ok(Written {
            before: Some(as_it_was(&saved, saved.rev)),
            records: json!(records),
            undoes: Some(undoes),
        })
    }
}
