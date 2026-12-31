//! Adds or changes a shop, with its location, its places of money and the accounts that are missing.

use laravel::db::{self, DatabaseError};
use laravel::numeric::Decimal;
use laravel::str::{self, Uuid};
use laravel::time::civil::{Date, Time};
use serde_json::{Value, json};

use super::cost_words::CostAccount;
use super::door::{Plan, Save, Work, Written};
use super::kinds::{Blanks, NeedsBlank, name_key};
use crate::accounting::accounts_service::MappedAccount;
use crate::accounting::{
    AccountService, CategoryMappingService, CreateFinancialAccountInput, FinancialAccountService, UpdateAccountInput,
};
use crate::batch_item::SAVED_AT_THE_SAME_TIME;
use crate::lock_order::{lock_financial_account_scopes, lock_shops, lock_workspace_no_key_update};
use crate::migration::write_authority::assert_operational_write_allowed;
use crate::models::{Account, Shop, ShopPlace};

const CASH: MappedAccount = MappedAccount {
    source_key: "default_cash",
    name: "Cash on Hand",
    account_type: "asset",
    subtype: "cash",
    first_number: 10100,
};
const BANK: MappedAccount = MappedAccount {
    source_key: "default_bank",
    name: "Cash in Bank",
    account_type: "asset",
    subtype: "bank",
    first_number: 10200,
};
const BOX_AT_HOME: MappedAccount = MappedAccount {
    source_key: "box_at_home",
    name: "Box at Home",
    account_type: "asset",
    subtype: "cash",
    first_number: 10110,
};
const GCASH: MappedAccount = MappedAccount {
    source_key: "gcash",
    name: "GCash",
    account_type: "asset",
    subtype: "e_wallet",
    first_number: 10120,
};
const HELPERS_PAY: MappedAccount = MappedAccount {
    source_key: "helpers_pay",
    name: "Helpers' Pay",
    account_type: "expense",
    subtype: "payroll_expenses",
    first_number: 60500,
};
const DRAWER_GAP: MappedAccount = MappedAccount {
    source_key: "drawer_gap",
    name: "Drawer Short or Over",
    account_type: "other_expense",
    subtype: "cash_over_short",
    first_number: 80200,
};
/// The account of a further drawer takes the next free number after Cash on Hand.
const FIRST_NUMBER_OF_FURTHER_DRAWERS: u32 = 10101;

pub(crate) struct ShopSave {
    shop_id: Option<Uuid>,
    name: String,
    colour: String,
    closes_at: Time,
    open_days: String,
    has_drawer: bool,
    has_box: bool,
    has_gcash: bool,
    stays_in_drawer: Decimal,
    asks_user_id: Option<i64>,
}

/// "20:30", with two digits on each side.
fn time_of_day(text: &str) -> Option<Time> {
    let (hour, minute) = text.split_once(':')?;
    let two_digits = |part: &str| {
        let is_right = part.len() == 2 && part.bytes().all(|byte| byte.is_ascii_digit());
        is_right.then(|| part.parse::<i8>().ok()).flatten()
    };
    Time::new(two_digits(hour)?, two_digits(minute)?, 0, 0).ok()
}

/// "123456" is open from Monday to Saturday: each day once, in order.
fn are_open_days(text: &str) -> bool {
    let days = text.as_bytes();
    days.iter().all(|day| (b'1'..=b'7').contains(day)) && days.windows(2).all(|pair| pair[0] < pair[1])
}

impl ShopSave {
    /// Takes the tokens of the places and the workspace row. False when a place that this shop would use was made
    /// during the wait.
    ///
    /// Decided: a shop uses a place only while it holds the token of that place, because a cost and a change of the
    /// place hold it too. No place can be made while the workspace row is held, so the places are read again after it.
    /// The token of a new place can not be taken then, because it comes before that row. So the caller gives both back
    /// and starts over once, and refuses when it happens again. The price is a save that a person sends again when two
    /// places are made during one save.
    async fn hold_places(&self, workspace_id: Uuid) -> laravel::Result<bool> {
        let held: Vec<Uuid> = db::query!("SELECT id FROM financial_accounts WHERE workspace_id = {workspace_id}")
            .select_as()
            .await?;
        lock_financial_account_scopes(workspace_id, held.iter().copied()).await?;
        lock_workspace_no_key_update(workspace_id).await?;
        // Without an answer here the plan refuses, with the same words as for a look.
        let needs = match self.needs(workspace_id).await {
            Ok(needs) => needs,
            Err(error) if error.is::<DatabaseError>() => return Err(error),
            Err(_) => return Ok(true),
        };
        Ok(needs.used_places().all(|place| held.contains(&place.id)))
    }
}

impl Work for ShopSave {
    type Plan = ShopPlan;

    fn read(blanks: &Blanks) -> Result<Self, Vec<NeedsBlank>> {
        let mut needs = Vec::new();
        let closes_at = time_of_day(&blanks.words("closes_at").expect("a needed blank"));
        if closes_at.is_none() {
            needs.push(NeedsBlank::new("closes_at", "Write a time, such as 20:30."));
        }
        let open_days = blanks.words("open_days").expect("a needed blank");
        if !are_open_days(&open_days) {
            needs.push(NeedsBlank::new(
                "open_days",
                "Write the open days in order, 1 for Monday to 7 for Sunday.",
            ));
        }
        let has_drawer = blanks.yes("drawer").expect("a needed blank");
        let stays_in_drawer = blanks.money("stays_in_drawer").unwrap_or_else(|| Decimal::from(0));
        if !has_drawer && !stays_in_drawer.is_zero() {
            needs.push(NeedsBlank::new(
                "stays_in_drawer",
                "Leave this empty for a shop without a drawer.",
            ));
        }
        let Some(closes_at) = closes_at.filter(|_| needs.is_empty()) else {
            return Err(needs);
        };
        Ok(Self {
            shop_id: blanks.id("shop"),
            name: blanks.words("name").expect("a needed blank"),
            colour: blanks.words("colour").expect("a needed blank"),
            closes_at,
            open_days,
            has_drawer,
            has_box: blanks.yes("box_at_home").expect("a needed blank"),
            has_gcash: blanks.yes("gcash").expect("a needed blank"),
            stays_in_drawer,
            asks_user_id: blanks.number("who_closes"),
        })
    }

    fn own_key(&self) -> Option<String> {
        None
    }

    async fn hold(&self, workspace_id: Uuid) -> laravel::Result<()> {
        lock_shops(workspace_id).await?;
        // Before the places, because a cost takes the row of its shop and then its place.
        if let Some(shop_id) = self.shop_id {
            db::query!("SELECT id FROM shops WHERE workspace_id = {workspace_id} AND id = {shop_id} FOR NO KEY UPDATE")
                .statement()
                .await?;
        }
        for _ in 0..2 {
            let mut savepoint = db::begin().await?;
            if savepoint.scope(async |_| self.hold_places(workspace_id).await).await? {
                return savepoint.commit().await;
            }
            savepoint.rollback().await?;
        }
        Err(laravel::Error::msg(SAVED_AT_THE_SAME_TIME))
    }

    /// Two open shops can not have the same name, so a second shop is refused and not asked about.
    async fn same_again(&self, _workspace_id: Uuid) -> laravel::Result<Option<String>> {
        Ok(None)
    }

    fn books_on(&self) -> Option<Date> {
        None
    }

    async fn plan(self, workspace_id: Uuid) -> laravel::Result<ShopPlan> {
        let old = match self.shop_id {
            Some(shop_id) => Some(open_shop(workspace_id, shop_id).await?),
            None => None,
        };
        let (name, shop_id) = (&self.name, self.shop_id);
        let other_names: Vec<String> = db::query!(
            "SELECT name FROM shops
             WHERE workspace_id = {workspace_id} AND closed_on IS NULL AND id IS DISTINCT FROM {shop_id}"
        )
        .select_as()
        .await?;
        if other_names.iter().any(|other| name_key(other) == name_key(name)) {
            return Err(laravel::Error::msg(format!(
                "There is a shop with the name {name} already."
            )));
        }
        if let Some(user_id) = self.asks_user_id {
            let is_member: Option<i64> = db::query!(
                "SELECT 1::BIGINT FROM workspace_members WHERE workspace_id = {workspace_id} AND user_id = {user_id}"
            )
            .scalar()
            .await?;
            if is_member.is_none() {
                return Err(laravel::Error::msg("The person who closes is not in this business."));
            }
        }

        let income = income_account(workspace_id, old.as_ref()).await?;
        // Decided: only the label of the income account says whether a business adds VAT, not its country and not its
        // list of accounts. The price is that a business with a wrong label is told to wait until the label is changed.
        if income.vat_classification.as_deref() == Some("vatable") {
            return Err(laravel::Error::msg(format!(
                "Shops can not add VAT to their sales yet, and the account {} is for sales with VAT. Please wait for it. Nothing was saved.",
                income.name
            )));
        }
        let needs = self.needs(workspace_id).await?;
        let location = location_of(workspace_id, name, old.as_ref()).await?;
        self.assert_one_role_each(workspace_id, &needs).await?;
        // Decided: the bank, the box at home and GCash are shared by all shops of the business, and only a drawer belongs
        // to one shop. The price is that two shops with a box each see one sum for both.
        let mut places = Vec::new();
        // Decided: a bank place that is missing is made here, so that a cost can be paid from it later. One that is there
        // is not checked, because a shop does not use the bank itself. The price is that a closed bank place is noticed
        // only when something is paid from it.
        if needs.bank.place.is_none() {
            places.push(mapped_place(workspace_id, "bank", "bank", &needs.bank).await?);
        }
        let new_drawer_name = match &old {
            Some(old) if old.name != self.name => NewDrawerName::of(workspace_id, old, &self.name).await?,
            _ => None,
        };
        if let Some(mut drawer) = drawer(workspace_id, &needs.drawer, &self.name).await? {
            if let Some(new) = &new_drawer_name
                && new.place_id.is_some()
            {
                drawer.name = new.name.clone();
            }
            places.push(drawer);
        }
        if let Some(found) = &needs.box_at_home {
            places.push(mapped_place(workspace_id, "box_at_home", "cash", found).await?);
        }
        if let Some(found) = &needs.gcash {
            places.push(mapped_place(workspace_id, "gcash", "ewallet", found).await?);
        }
        let numbered = |account: Option<Account>| account.map(CostAccount::from);
        let accounts = vec![
            ("bank", &BANK, numbered(needs.bank.account)),
            ("helpers_pay", &HELPERS_PAY, numbered(needs.helpers_pay)),
            ("drawer_gap", &DRAWER_GAP, numbered(needs.drawer_gap)),
        ];
        Ok(ShopPlan {
            shop: self,
            old,
            location,
            income,
            places,
            accounts,
            new_drawer_name,
        })
    }
}

/// The account of a role, and the place of money on it, when they are there already.
struct Found {
    wanted: &'static MappedAccount,
    account: Option<Account>,
    place: Option<ShopPlace>,
    is_mapped: bool,
}

/// Where the drawer of a shop is.
enum DrawerNeed {
    /// The shop has no drawer.
    None,
    /// The drawer that belongs to the shop.
    Own(ShopPlace),
    /// Cash on Hand, which no other shop uses.
    Cash(Box<Found>),
    /// A new drawer with an account of its own.
    Further,
}

/// The accounts and the places of money that a shop needs, as they are now.
struct Needs {
    drawer: DrawerNeed,
    /// The account of Cash on Hand. For a shop that does not look for it, only its mapping counts.
    cash_account_id: Option<Uuid>,
    bank: Found,
    box_at_home: Option<Found>,
    gcash: Option<Found>,
    helpers_pay: Option<Account>,
    drawer_gap: Option<Account>,
}

impl Needs {
    /// The places that are there already and that the shop will use. The bank is not one of them, because a shop does not
    /// use it itself.
    fn used_places(&self) -> impl Iterator<Item = &ShopPlace> {
        let drawer = match &self.drawer {
            DrawerNeed::Own(place) => Some(place),
            DrawerNeed::Cash(found) => found.place.as_ref(),
            DrawerNeed::None | DrawerNeed::Further => None,
        };
        let shared = [&self.box_at_home, &self.gcash];
        drawer.into_iter().chain(
            shared
                .into_iter()
                .filter_map(|found| found.as_ref().and_then(|found| found.place.as_ref())),
        )
    }
}

/// Decided: the account of a role is found in this order: the mapping, the one active account of that type that has the
/// name of the role, and the account of the one active place of money of that kind that has the name. Only then a new
/// account and a new place are made, so that a person who has a GCash already does not get a second one. When two fit in
/// one step, nobody knows which one was meant, and it is refused. The price is that a place that a person named like a
/// role for something else is used. They can point the mapping at another account.
async fn find_role(workspace_id: Uuid, account_kind: &str, wanted: &'static MappedAccount) -> laravel::Result<Found> {
    let mapped = CategoryMappingService::find_account(workspace_id, wanted.source_key).await?;
    let is_mapped = mapped.is_some();
    let account = match mapped {
        Some(account) => Some(account),
        None => match CategoryMappingService::find_account_to_use(workspace_id, wanted).await? {
            Some(account) => Some(account),
            None => account_of_named_place(workspace_id, account_kind, wanted.name).await?,
        },
    };
    let place = match &account {
        Some(account) => place_on(workspace_id, account.id).await?,
        None => None,
    };
    Ok(Found {
        wanted,
        account,
        place,
        is_mapped,
    })
}

async fn account_of_named_place(
    workspace_id: Uuid,
    account_kind: &str,
    name: &str,
) -> laravel::Result<Option<Account>> {
    let mut named: Vec<(Uuid, String)> = db::query!(
        "SELECT a.id, p.name
         FROM financial_accounts p
         JOIN accounts a ON a.workspace_id = p.workspace_id AND a.id = p.account_id
         WHERE p.workspace_id = {workspace_id} AND p.account_kind = {account_kind} AND p.is_active AND a.is_active"
    )
    .select_as()
    .await?;
    named.retain(|(_, other)| name_key(other) == name_key(name));
    match named.as_slice() {
        [] => Ok(None),
        [(account_id, _)] => account_with_id(workspace_id, *account_id).await.map(Some),
        _ => Err(laravel::Error::msg(format!(
            "More than one place of money is called {name}. Give all but one of them another name first."
        ))),
    }
}

impl ShopSave {
    /// Decided: a look and a save ask only this function which accounts and which places the shop needs and how they are
    /// found, and a save adds the locks, so that both give the same answer when nothing changed in between. The price is
    /// that a save asks twice, once for the locks and once for the plan.
    async fn needs(&self, workspace_id: Uuid) -> laravel::Result<Needs> {
        let own = if self.has_drawer {
            own_drawer(workspace_id, self.shop_id).await?
        } else {
            None
        };
        let (drawer, cash_account_id) = match own {
            None if self.has_drawer => {
                let cash = find_role(workspace_id, "cash", &CASH).await?;
                let cash_account_id = cash.account.as_ref().map(|account| account.id);
                let is_free = match &cash.place {
                    Some(place) => is_cash_free(workspace_id, self.shop_id, place.id).await?,
                    None => true,
                };
                let drawer = if is_free {
                    DrawerNeed::Cash(Box::new(cash))
                } else {
                    DrawerNeed::Further
                };
                (drawer, cash_account_id)
            }
            own => {
                let cash = CategoryMappingService::find_account(workspace_id, CASH.source_key).await?;
                (own.map_or(DrawerNeed::None, DrawerNeed::Own), cash.map(|cash| cash.id))
            }
        };
        let box_at_home = if self.has_box {
            Some(find_role(workspace_id, "cash", &BOX_AT_HOME).await?)
        } else {
            None
        };
        let gcash = if self.has_gcash {
            Some(find_role(workspace_id, "ewallet", &GCASH).await?)
        } else {
            None
        };
        Ok(Needs {
            drawer,
            cash_account_id,
            bank: find_role(workspace_id, "bank", &BANK).await?,
            box_at_home,
            gcash,
            helpers_pay: CategoryMappingService::find_account_to_use(workspace_id, &HELPERS_PAY).await?,
            drawer_gap: CategoryMappingService::find_account_to_use(workspace_id, &DRAWER_GAP).await?,
        })
    }
}

/// A place of money of the shop, and what of it is there already.
struct PlannedPlace {
    role: &'static str,
    name: String,
    account_kind: &'static str,
    account: PlannedAccount,
    /// The account that is there already.
    known_account: Option<CostAccount>,
    place_id: Option<Uuid>,
}

enum PlannedAccount {
    Mapped(&'static MappedAccount),
    /// The own account of a further drawer.
    OfDrawer,
}

pub(crate) struct ShopPlan {
    shop: ShopSave,
    old: Option<Shop>,
    /// The location that is there already, with its name after the save.
    location: Option<(Uuid, String)>,
    income: Account,
    places: Vec<PlannedPlace>,
    /// Accounts that every shop needs and that get a mapping, with the account that is there already.
    accounts: Vec<(&'static str, &'static MappedAccount, Option<CostAccount>)>,
    new_drawer_name: Option<NewDrawerName>,
}

/// The name that the drawer of a shop gets when the shop gets another name, and what of the drawer takes it.
struct NewDrawerName {
    name: String,
    place_id: Option<Uuid>,
    account_id: Option<Uuid>,
}

pub(super) async fn open_shop(workspace_id: Uuid, shop_id: Uuid) -> laravel::Result<Shop> {
    db::query!(
        "SELECT id, workspace_id, name, colour, dimension_id, income_account_id, drawer_place_id, box_place_id,
                gcash_place_id, closes_at, day_ends_at, open_days, stays_in_drawer, asks_user_id, closed_on,
                created_at, updated_at
         FROM shops
         WHERE workspace_id = {workspace_id} AND id = {shop_id} AND closed_on IS NULL"
    )
    .select_one_as()
    .await?
    .ok_or_else(|| laravel::Error::msg("This shop is not in this business, or it is closed."))
}

/// The location of a shop, or nothing when it gets a new one.
///
/// Decided: the door keeps the name of a shop on one active location, by the rule of the import for names, so that an
/// import finds it. A new shop takes the location that has its name already, unless a shop has it or there are two. The
/// price is that a rename never joins two locations: it is refused, and joining them is a later change. The other ways to
/// add a location, the reference page and a move from another program, do not check names yet, which is a later change.
///
/// Decided: a location gets the spelling of the shop when the shop takes it or gets another name, and in no other save.
/// The price is that a location that a person renamed on its own keeps that name until the shop is renamed.
async fn location_of(workspace_id: Uuid, name: &str, old: Option<&Shop>) -> laravel::Result<Option<(Uuid, String)>> {
    if let Some(old) = old
        && old.name == name
    {
        let location_id = old.dimension_id;
        return db::query!(
            "SELECT id, name FROM dimensions WHERE workspace_id = {workspace_id} AND id = {location_id}"
        )
        .select_one_as()
        .await;
    }
    let own_id = old.map(|old| old.dimension_id);
    let mut found: Vec<(Uuid, String, bool)> = db::query!(
        "SELECT d.id, d.name,
                EXISTS (SELECT 1 FROM shops s WHERE s.workspace_id = d.workspace_id AND s.dimension_id = d.id)
         FROM dimensions d
         WHERE d.workspace_id = {workspace_id} AND d.dimension_type = 'location' AND d.is_active
           AND d.id IS DISTINCT FROM {own_id}"
    )
    .select_as()
    .await?;
    found.retain(|(_, other, _)| name_key(other) == name_key(name));
    let why = match (own_id, found.as_slice()) {
        (_, []) => return Ok(own_id.map(|id| (id, name.to_string()))),
        (None, [(id, _, false)]) => return Ok(Some((*id, name.to_string()))),
        (None, [(_, other, true)]) => format!("The location {other} belongs to another shop. Choose another name."),
        (None, _) => format!("More than one location is called {name}. Choose another name."),
        (Some(_), [(_, other, _), ..]) => format!("A location called {other} already exists. Choose another name."),
    };
    Err(laravel::Error::msg(why))
}

/// A shop keeps the income account that it started with. The row lock keeps the account active until the save ends.
///
/// Decided: a look takes this shared lock too, because it plans in the same way as a save. The price is that it waits
/// while somebody changes this one account.
async fn income_account(workspace_id: Uuid, old: Option<&Shop>) -> laravel::Result<Account> {
    let account_id = match old {
        Some(old) => old.income_account_id,
        None => {
            CategoryMappingService::find_account(workspace_id, "default_revenue")
                .await?
                .ok_or_else(|| {
                    laravel::Error::msg("This business has no account for its sales. Choose a list of accounts first.")
                })?
                .id
        }
    };
    let account = held_account(workspace_id, account_id).await?;
    if !account.is_active {
        return Err(laravel::Error::msg(format!(
            "The income account '{} {}' of the shop is not active. Activate it first.",
            account.account_number, account.name
        )));
    }
    Ok(account)
}

async fn held_account(workspace_id: Uuid, account_id: Uuid) -> laravel::Result<Account> {
    db::query!(
        "SELECT id, workspace_id, parent_id, account_number, name, account_type, subtype, normal_balance,
                currency_code, description, is_system, is_active, bir_income_category, vat_classification,
                is_vat_exempt, default_atc_code, created_at, updated_at
         FROM accounts
         WHERE workspace_id = {workspace_id} AND id = {account_id}
         FOR SHARE"
    )
    .select_one_as()
    .await?
    .ok_or_else(|| laravel::Error::msg("An account of this shop is gone"))
}

/// The place on an account. An account holds at most one.
async fn place_on(workspace_id: Uuid, account_id: Uuid) -> laravel::Result<Option<ShopPlace>> {
    db::query!(
        "SELECT id, account_id, name, account_kind, shop_id FROM financial_accounts
         WHERE workspace_id = {workspace_id} AND account_id = {account_id}"
    )
    .select_one_as()
    .await
}

/// Decided: a place that a person made on the account is used as it is, or the save is refused. It is never changed
/// here, because its bank checks belong to it. The price is one trip to another page.
async fn assert_usable(
    workspace_id: Uuid,
    place: &ShopPlace,
    role: &str,
    account_kind: &str,
    wanted: &MappedAccount,
    is_mapped: bool,
) -> laravel::Result<()> {
    let place_id = place.id;
    let state: Option<(bool, String, String, String)> = db::query!(
        "SELECT p.is_active, p.currency_code, w.functional_currency, a.name
         FROM financial_accounts p
         JOIN accounts a ON a.id = p.account_id
         JOIN workspaces w ON w.id = p.workspace_id
         WHERE p.workspace_id = {workspace_id} AND p.id = {place_id}"
    )
    .select_one_as()
    .await?;
    let (is_active, currency, functional_currency, account_name) =
        state.ok_or_else(|| laravel::Error::msg("A place of money of this shop is gone"))?;
    let name = &place.name;
    // The kind comes first, because a place of another kind is of no use when it is opened.
    if place.account_kind != account_kind {
        // An account that was found by its name has no mapping yet that a person can change.
        let advice = if is_mapped {
            format!(
                "Point the mapping '{}' of {} at another account under Category Mappings.",
                wanted.source_key.replace('_', " "),
                role_words(role)
            )
        } else {
            format!(
                "Give the account {account_name} another name first, then the shop gets a {} account of its own.",
                wanted.name
            )
        };
        return Err(laravel::Error::msg(format!(
            "{name} is of the kind '{}', not '{}'. Its kind cannot be changed. {advice}",
            kind_words(&place.account_kind),
            kind_words(account_kind),
        )));
    }
    if !is_active {
        return Err(laravel::Error::msg(format!(
            "{name} is closed. Open it under Financial Accounts first."
        )));
    }
    if currency != functional_currency {
        return Err(laravel::Error::msg(format!(
            "{name} holds {currency} and the business uses {functional_currency}. Change its currency under Financial Accounts first."
        )));
    }
    Ok(())
}

/// The kinds of financial accounts, as the page shows them.
fn kind_words(account_kind: &str) -> &str {
    match account_kind {
        "bank" => "Bank Account",
        "cash" => "Cash on Hand",
        "ewallet" => "E-Wallet",
        "credit_card" => "Credit Card",
        _ => "Other",
    }
}

fn role_words(role: &str) -> &str {
    match role {
        "drawer" => "the drawer",
        "bank" => "the bank",
        "box_at_home" => "the box at home",
        _ => "GCash",
    }
}

impl ShopSave {
    /// Decided: the drawer, the bank, the box at home and GCash each have an account of their own, so that what comes
    /// into one is never counted in another. The save is refused when this shop uses one of the two that share an
    /// account, also when it does not use the other, because another shop may. The price is that a person changes the
    /// mapping first, and that nothing is saved until then.
    ///
    /// Decided: shop.save never makes a place of money on an account that another role's mapping points at, whether or
    /// not this shop uses that role. A place that is there already is not checked when the shop does not use it. The
    /// price is that a shop without a drawer is refused too, until the bank has an account of its own.
    ///
    /// Decided: for a role that this shop does not use and that this save does not make, only the mapping is looked at,
    /// so that two accounts with the name of that role do not stop this shop. The price is that they are noticed only by
    /// the first shop that uses the role.
    async fn assert_one_role_each(&self, workspace_id: Uuid, needs: &Needs) -> laravel::Result<()> {
        let drawer_account_id = match &needs.drawer {
            DrawerNeed::Own(own) => Some(own.account_id),
            DrawerNeed::Cash(_) => needs.cash_account_id,
            DrawerNeed::None | DrawerNeed::Further => None,
        };
        let mut others: Vec<(&str, Uuid, bool)> = Vec::new();
        others.extend(drawer_account_id.map(|id| ("the drawer", id, true)));
        for (role, wanted, found, is_used) in [
            ("the bank", &BANK, Some(&needs.bank), false),
            ("the box at home", &BOX_AT_HOME, needs.box_at_home.as_ref(), true),
            ("GCash", &GCASH, needs.gcash.as_ref(), true),
        ] {
            let account = match found {
                Some(found) => found.account.clone(),
                None => CategoryMappingService::find_account(workspace_id, wanted.source_key).await?,
            };
            let Some(account) = account else {
                continue;
            };
            let place = found.and_then(|found| found.place.as_ref());
            let is_made = found.is_some() && place.is_none();
            let is_used = found.is_some() && is_used || is_made;
            let is_a_drawer = is_used && place.is_some_and(|place| place.shop_id.is_some());
            let other = others
                .iter()
                .find(|(_, id, other_is_used)| *id == account.id && (is_used || *other_is_used))
                .map(|(role, ..)| *role)
                .or((is_made && needs.cash_account_id == Some(account.id)).then_some("the drawer"));
            if let Some(other) = other.or(is_a_drawer.then_some("the drawer of a shop")) {
                return Err(laravel::Error::msg(format!(
                    "The account '{} {}' is for both {other} and {role}. Give each its own account first.",
                    account.account_number, account.name
                )));
            }
            others.push((role, account.id, is_used));
        }
        Ok(())
    }
}

async fn mapped_place(
    workspace_id: Uuid,
    role: &'static str,
    account_kind: &'static str,
    found: &Found,
) -> laravel::Result<PlannedPlace> {
    if let Some(place) = &found.place {
        assert_usable(workspace_id, place, role, account_kind, found.wanted, found.is_mapped).await?;
    }
    Ok(PlannedPlace {
        role,
        name: found
            .place
            .as_ref()
            .map_or(found.wanted.name.to_string(), |place| place.name.clone()),
        account_kind,
        account: PlannedAccount::Mapped(found.wanted),
        known_account: found.account.clone().map(CostAccount::from),
        place_id: found.place.as_ref().map(|place| place.id),
    })
}

/// The name of a further drawer and of its account.
fn drawer_name(shop_name: &str) -> String {
    format!("Drawer {shop_name}")
}

/// Whether a drawer still has a name that it was given for a shop with this name: "Drawer Night Food", or that with a
/// number from 2.
fn is_given_name(name: &str, shop_name: &str) -> bool {
    let Some(rest) = name.strip_prefix(&drawer_name(shop_name)) else {
        return false;
    };
    let number = rest.strip_prefix(' ').and_then(|number| number.parse::<u32>().ok());
    rest.is_empty() || number.is_some_and(|number| number >= 2)
}

/// Decided: a drawer gets a name that no other active account and no other active place has, by the rule of the import
/// for names, so that an import that names it finds exactly one. A number follows when the name is taken. The price is a
/// name such as "Drawer Night Food 2".
async fn free_drawer_name(workspace_id: Uuid, shop_name: &str, own: Option<&ShopPlace>) -> laravel::Result<String> {
    let (own_place_id, own_account_id) = (own.map(|own| own.id), own.map(|own| own.account_id));
    let names: Vec<String> = db::query!(
        "SELECT name FROM accounts
         WHERE workspace_id = {workspace_id} AND is_active AND id IS DISTINCT FROM {own_account_id}
         UNION ALL
         SELECT name FROM financial_accounts
         WHERE workspace_id = {workspace_id} AND is_active AND id IS DISTINCT FROM {own_place_id}"
    )
    .select_as()
    .await?;
    let is_free = |wanted: &str| names.iter().all(|name| name_key(name) != name_key(wanted));
    let first = drawer_name(shop_name);
    if is_free(&first) {
        return Ok(first);
    }
    (2..=names.len() + 2)
        .map(|number| format!("{first} {number}"))
        .find(|name| is_free(name))
        .ok_or_else(|| laravel::Error::msg("There is no free name for the drawer"))
}

impl NewDrawerName {
    /// Decided: the place and the account of a drawer take the new name of the shop each on its own, only while they have
    /// the name that they were given here. The price is that a name that a person typed in the same form changes too.
    async fn of(workspace_id: Uuid, old: &Shop, shop_name: &str) -> laravel::Result<Option<Self>> {
        let Some(own) = own_drawer(workspace_id, Some(old.id)).await? else {
            return Ok(None);
        };
        let account = account_with_id(workspace_id, own.account_id).await?;
        let place_id = is_given_name(&own.name, &old.name).then_some(own.id);
        let account_id = is_given_name(&account.name, &old.name).then_some(account.id);
        if place_id.is_none() && account_id.is_none() {
            return Ok(None);
        }
        Ok(Some(Self {
            name: free_drawer_name(workspace_id, shop_name, Some(&own)).await?,
            place_id,
            account_id,
        }))
    }

    async fn write(&self, workspace_id: Uuid) -> laravel::Result<()> {
        let name = &self.name;
        if let Some(place_id) = self.place_id {
            db::query!(
                "UPDATE financial_accounts SET name = {name}, updated_at = now()
                 WHERE workspace_id = {workspace_id} AND id = {place_id}"
            )
            .update()
            .await?;
        }
        if let Some(account_id) = self.account_id {
            let account = held_account(workspace_id, account_id).await?;
            let input = UpdateAccountInput {
                parent_id: account.parent_id,
                name: name.clone(),
                subtype: account.subtype,
                description: account.description,
                bir_income_category: account.bir_income_category,
                vat_classification: account.vat_classification,
                is_vat_exempt: account.is_vat_exempt,
                default_atc_code: account.default_atc_code,
            };
            AccountService::update(workspace_id, account_id, input).await?;
        }
        Ok(())
    }
}

async fn account_with_id(workspace_id: Uuid, account_id: Uuid) -> laravel::Result<Account> {
    db::query!(
        "SELECT id, workspace_id, parent_id, account_number, name, account_type, subtype, normal_balance,
                currency_code, description, is_system, is_active, bir_income_category, vat_classification,
                is_vat_exempt, default_atc_code, created_at, updated_at
         FROM accounts
         WHERE workspace_id = {workspace_id} AND id = {account_id}"
    )
    .select_one_as()
    .await?
    .ok_or_else(|| laravel::Error::msg("An account of this shop is gone"))
}

async fn own_drawer(workspace_id: Uuid, shop_id: Option<Uuid>) -> laravel::Result<Option<ShopPlace>> {
    db::query!(
        "SELECT id, account_id, name, account_kind, shop_id FROM financial_accounts
         WHERE workspace_id = {workspace_id} AND shop_id = {shop_id}"
    )
    .select_one_as()
    .await
}

/// Decided: the drawer of a shop is a place that this shop alone uses, because the shop counts it in the evening. The
/// place on Cash on Hand becomes a drawer only when it is not there yet, or when it has no shop, no open shop has it as
/// its box or its GCash, and it has no money lines of another shop. The price is one more account for a shop that
/// comes later.
///
/// The column `shop_id` of the place says for which shop it was made or taken as a drawer, and it stays when the shop
/// gives the drawer up. The column `drawer_place_id` of the shop says which place is its drawer now.
///
/// Decided: a money line of another shop counts here also when it was taken back, because its entries stay in the
/// history of the account, and a drawer is one shop's place alone. The price is that after a cost from Cash on Hand was
/// undone, another shop still gets a drawer account of its own.
async fn is_cash_free(workspace_id: Uuid, shop_id: Option<Uuid>, place_id: Uuid) -> laravel::Result<bool> {
    let is_taken: Option<bool> = db::query!(
        "SELECT EXISTS (
             SELECT 1 FROM financial_accounts p
             WHERE p.workspace_id = {workspace_id} AND p.id = {place_id}
               AND (p.shop_id IS NOT NULL
                    OR EXISTS (
                        SELECT 1 FROM shops s
                        WHERE s.workspace_id = p.workspace_id AND s.closed_on IS NULL
                          AND p.id IN (s.box_place_id, s.gcash_place_id)
                    )
                    OR EXISTS (
                        SELECT 1 FROM money_lines m
                        WHERE m.workspace_id = p.workspace_id AND m.place_id = p.id
                          AND m.shop_id IS DISTINCT FROM {shop_id}
                    ))
         )"
    )
    .scalar()
    .await?;
    Ok(is_taken != Some(true))
}

/// Decided: a drawer stays with its shop, also when the shop has no drawer for a while. A shop gets Cash on Hand while
/// it is free, and else an account of its own. The price is an account that stays in the list when a shop gives its
/// drawer up.
async fn drawer(workspace_id: Uuid, need: &DrawerNeed, shop_name: &str) -> laravel::Result<Option<PlannedPlace>> {
    let place = match need {
        DrawerNeed::None => return Ok(None),
        DrawerNeed::Cash(found) => mapped_place(workspace_id, "drawer", "cash", found).await?,
        DrawerNeed::Own(own) => {
            assert_usable(workspace_id, own, "drawer", "cash", &CASH, true).await?;
            PlannedPlace {
                role: "drawer",
                name: own.name.clone(),
                account_kind: "cash",
                account: PlannedAccount::OfDrawer,
                known_account: Some(account_with_id(workspace_id, own.account_id).await?.into()),
                place_id: Some(own.id),
            }
        }
        DrawerNeed::Further => PlannedPlace {
            role: "drawer",
            name: free_drawer_name(workspace_id, shop_name, None).await?,
            account_kind: "cash",
            account: PlannedAccount::OfDrawer,
            known_account: None,
            place_id: None,
        },
    };
    Ok(Some(place))
}

impl PlannedPlace {
    async fn find_or_make(&self, workspace_id: Uuid) -> laravel::Result<Uuid> {
        // Also for a place that is there, because its account can be found by a name and have no mapping yet.
        let mapped = match self.account {
            PlannedAccount::Mapped(wanted) => {
                let known_id = self.known_account.as_ref().map(|account| account.id);
                Some(CategoryMappingService::map_or_make_account(workspace_id, wanted, known_id).await?)
            }
            PlannedAccount::OfDrawer => None,
        };
        if let Some(place_id) = self.place_id {
            return Ok(place_id);
        }
        let account = match mapped {
            Some(account) => account,
            None => {
                AccountService::create_with_next_number(
                    workspace_id,
                    FIRST_NUMBER_OF_FURTHER_DRAWERS,
                    &self.name,
                    "asset",
                    "cash",
                )
                .await?
            }
        };
        let place = CreateFinancialAccountInput {
            account_id: account.id,
            name: self.name.clone(),
            institution_name: None,
            account_mask: None,
            account_kind: self.account_kind.into(),
            currency_code: None,
        };
        Ok(FinancialAccountService::create(workspace_id, place).await?.id)
    }
}

impl Plan for ShopPlan {
    /// With the accounts by their ID and number, and the shop as it is now, so that a save from a card that is older than
    /// the last change is asked about.
    fn shown(&self) -> Value {
        let places: Vec<Value> = self
            .places
            .iter()
            .map(|place| {
                json!({
                    "place": place.role,
                    "name": place.name,
                    "is_new": place.place_id.is_none(),
                    "account_id": place.known_account.as_ref().map(|account| account.id),
                    "account_number": place.known_account.as_ref().map(|account| &account.account_number),
                })
            })
            .collect();
        // The bank is shown with the places when this save makes its place.
        let accounts: Vec<Value> = self
            .accounts
            .iter()
            .filter(|(role, ..)| *role != "bank")
            .map(|(role, wanted, known)| {
                json!({
                    "account": role,
                    "name": known.as_ref().map_or(wanted.name, |account| &account.name),
                    "is_new": known.is_none(),
                    "account_id": known.as_ref().map(|account| account.id),
                    "account_number": known.as_ref().map(|account| &account.account_number),
                })
            })
            .collect();
        let location_name = self.location.as_ref().map_or(&self.shop.name, |(_, name)| name);
        json!({
            "lines": [],
            "income_account": self.income.name,
            "income_account_id": self.income.id,
            "income_account_number": self.income.account_number,
            "location": { "name": location_name, "is_new": self.location.is_none() },
            "places": places,
            "accounts": accounts,
            "shop_now": self.old,
        })
    }

    fn closed_month(&self) -> Option<String> {
        None
    }

    async fn write(self, save: &Save) -> laravel::Result<Written> {
        let workspace_id = save.workspace_id;
        assert_operational_write_allowed(workspace_id).await?;
        if let Some(new) = &self.new_drawer_name {
            new.write(workspace_id).await?;
        }
        let (mut drawer_place_id, mut box_place_id, mut gcash_place_id) = (None, None, None);
        for place in &self.places {
            let place_id = place.find_or_make(workspace_id).await?;
            match place.role {
                "drawer" => drawer_place_id = Some(place_id),
                "box_at_home" => box_place_id = Some(place_id),
                "gcash" => gcash_place_id = Some(place_id),
                _ => {}
            }
        }
        for (_, wanted, known) in &self.accounts {
            let known_id = known.as_ref().map(|account| account.id);
            CategoryMappingService::map_or_make_account(workspace_id, wanted, known_id).await?;
        }

        let ShopSave {
            name,
            colour,
            closes_at,
            open_days,
            stays_in_drawer,
            asks_user_id,
            ..
        } = self.shop;
        let shop_id = match &self.old {
            Some(old) => {
                let shop_id = old.id;
                db::query!(
                    "UPDATE shops
                     SET name = {name}, colour = {colour}, drawer_place_id = {drawer_place_id},
                         box_place_id = {box_place_id}, gcash_place_id = {gcash_place_id},
                         closes_at = {closes_at}, open_days = {open_days}, stays_in_drawer = {stays_in_drawer},
                         asks_user_id = {asks_user_id}, updated_at = now()
                     WHERE workspace_id = {workspace_id} AND id = {shop_id}"
                )
                .update()
                .await?;
                if old.name != name {
                    rename_location(workspace_id, old.dimension_id, &name).await?;
                }
                shop_id
            }
            None => {
                let (shop_id, income_account_id) = (str::uuid(), self.income.id);
                let dimension_id = match self.location {
                    Some((location_id, _)) => {
                        rename_location(workspace_id, location_id, &name).await?;
                        location_id
                    }
                    None => make_location(workspace_id, &name).await?,
                };
                db::query!(
                    "INSERT INTO shops (
                         id, workspace_id, name, colour, dimension_id, income_account_id, drawer_place_id,
                         box_place_id, gcash_place_id, closes_at, open_days, stays_in_drawer, asks_user_id
                     )
                     VALUES (
                         {shop_id}, {workspace_id}, {name}, {colour}, {dimension_id}, {income_account_id},
                         {drawer_place_id}, {box_place_id}, {gcash_place_id}, {closes_at}, {open_days},
                         {stays_in_drawer}, {asks_user_id}
                     )"
                )
                .insert()
                .await?;
                shop_id
            }
        };
        if let Some(place_id) = drawer_place_id {
            db::query!(
                "UPDATE financial_accounts SET shop_id = {shop_id}, updated_at = now()
                 WHERE workspace_id = {workspace_id} AND id = {place_id} AND shop_id IS NULL"
            )
            .update()
            .await?;
        }
        Ok(Written {
            before: self.old.as_ref().map(serde_json::to_value).transpose()?,
            records: json!([{ "type": "shop", "id": shop_id, "entries": 0 }]),
            undoes: None,
        })
    }
}

async fn rename_location(workspace_id: Uuid, location_id: Uuid, name: &str) -> laravel::Result<()> {
    db::query!(
        "UPDATE dimensions SET name = {name}, updated_at = now()
         WHERE workspace_id = {workspace_id} AND id = {location_id}"
    )
    .update()
    .await?;
    Ok(())
}

/// The location that the journal lines of the shop carry. Another person can take the same code at the same moment,
/// because the page for locations does not hold the workspace.
async fn make_location(workspace_id: Uuid, name: &str) -> laravel::Result<Uuid> {
    let id = str::uuid();
    db::query!(
        "INSERT INTO dimensions (id, workspace_id, dimension_type, code, name)
         SELECT {id}::uuid, {workspace_id}::uuid, 'location', 'SHOP-' || number, {name}::text
         FROM generate_series(1, 10000) AS number
         WHERE NOT EXISTS (
             SELECT 1 FROM dimensions
             WHERE workspace_id = {workspace_id} AND dimension_type = 'location' AND code = 'SHOP-' || number
         )
         ORDER BY number
         LIMIT 1"
    )
    .insert()
    .await
    .map_err(|error| {
        if db::is_unique_violation(&error) {
            laravel::Error::msg(SAVED_AT_THE_SAME_TIME)
        } else {
            error
        }
    })?;
    Ok(id)
}
