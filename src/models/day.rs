//! What a shop did on a day.

use std::str::FromStr;

use laravel::db;
use laravel::model::model;
use laravel::numeric::Decimal;
use laravel::str::Uuid;
use laravel::time::{
    Timestamp,
    civil::{Date, Time},
};

#[model]
pub struct Shop {
    pub id: Uuid,
    pub workspace_id: Uuid,
    pub name: String,
    pub colour: String,
    /// The location that its journal lines carry.
    pub dimension_id: Uuid,
    pub income_account_id: Uuid,
    pub drawer_place_id: Option<Uuid>,
    pub box_place_id: Option<Uuid>,
    pub gcash_place_id: Option<Uuid>,
    pub closes_at: Time,
    /// Until this time in the morning it is still the day before.
    pub day_ends_at: Time,
    /// 1 is Monday.
    pub open_days: String,
    pub stays_in_drawer: Decimal,
    pub asks_user_id: Option<i64>,
    pub closed_on: Option<Date>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[model]
pub struct Cost {
    pub id: Uuid,
    pub workspace_id: Uuid,
    pub shop_id: Uuid,
    pub shop_day_id: Option<Uuid>,
    pub day: Date,
    pub person_id: Option<Uuid>,
    pub what: String,
    pub account_id: Uuid,
    pub total: Decimal,
    pub currency: String,
    pub state: String,
    pub came_from: String,
    pub rev: i32,
    pub replaces_id: Option<Uuid>,
    pub created_by: Option<i64>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[model]
pub struct MoneyLine {
    pub id: Uuid,
    pub workspace_id: Uuid,
    /// The lines of one save.
    pub group_id: Uuid,
    pub day: Date,
    pub shop_id: Uuid,
    pub shop_day_id: Option<Uuid>,
    pub place_id: Uuid,
    pub direction: String,
    pub amount: Decimal,
    pub why: String,
    pub person_id: Option<Uuid>,
    pub cost_id: Option<Uuid>,
    pub sale_id: Option<Uuid>,
    pub state: String,
    pub came_from: String,
    pub created_by: Option<i64>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

/// The one row of a shop and a day. It holds the count of the drawer.
#[model]
pub struct ShopDay {
    pub id: Uuid,
    pub workspace_id: Uuid,
    pub shop_id: Uuid,
    pub day: Date,
    /// `open`, `waiting`, `saved` or `rest`.
    pub state: String,
    pub start_amount: Option<Decimal>,
    pub counted_amount: Option<Decimal>,
    pub should_be: Option<Decimal>,
    pub said_total: Option<Decimal>,
    pub gap: Option<Decimal>,
    pub gap_answer: Option<String>,
    pub stays_for_tomorrow: Option<Decimal>,
    pub sure: bool,
    pub saved_by: Option<i64>,
    pub saved_at: Option<Timestamp>,
    pub rev: i32,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[model]
pub struct Sale {
    pub id: Uuid,
    pub workspace_id: Uuid,
    pub shop_id: Uuid,
    pub shop_day_id: Option<Uuid>,
    pub till: String,
    /// `day_total`, `unpaid` or `old_debt`. One that is not paid is inside the total of its day.
    pub kind: String,
    pub state: String,
    pub day: Date,
    pub happened_at: Option<Timestamp>,
    pub total: Decimal,
    /// How much of an old debt a balance holds that no card wrote. It has no entry.
    pub taken: Decimal,
    pub discount: Decimal,
    pub tax_total: Decimal,
    pub currency: String,
    pub person_id: Option<Uuid>,
    pub inside_sale_id: Option<Uuid>,
    pub due_on: Option<Date>,
    pub paper_number: Option<String>,
    pub income_account_id: Option<Uuid>,
    pub income_category: Option<String>,
    pub vat_class: Option<String>,
    pub sure: bool,
    pub came_from: String,
    pub rev: i32,
    pub replaces_id: Option<Uuid>,
    pub created_by: Option<i64>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

/// The kinds of `financial_accounts`.
pub enum PlaceKind {
    Bank,
    Cash,
    CreditCard,
    Ewallet,
    Other,
}

impl FromStr for PlaceKind {
    type Err = laravel::Error;

    fn from_str(kind: &str) -> laravel::Result<Self> {
        match kind {
            "bank" => Ok(Self::Bank),
            "cash" => Ok(Self::Cash),
            "credit_card" => Ok(Self::CreditCard),
            "ewallet" => Ok(Self::Ewallet),
            "other" => Ok(Self::Other),
            unknown => Err(laravel::Error::msg(format!(
                "Unknown kind of financial account: {unknown}"
            ))),
        }
    }
}

/// A row of `financial_accounts` as a shop sees it. A place without a shop is shared by all shops of the business.
#[derive(Debug, Clone, db::FromRow)]
pub struct ShopPlace {
    pub id: Uuid,
    pub account_id: Uuid,
    pub name: String,
    pub account_kind: String,
    pub shop_id: Option<Uuid>,
}
