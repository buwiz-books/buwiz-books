//! What a shop did on a day.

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
    pub place_id: Uuid,
    pub direction: String,
    pub amount: Decimal,
    pub why: String,
    pub person_id: Option<Uuid>,
    pub cost_id: Option<Uuid>,
    pub state: String,
    pub came_from: String,
    pub created_by: Option<i64>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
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
