//! The pages with the cards of a shop. They only read: every change goes through the door.

use std::collections::BTreeMap;

use laravel::db;
use laravel::http::{IntoResponse, Json, Request, Response};
use laravel::inertia::{Inertia, Page, props};
use laravel::lang;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde::Serialize;
use serde_json::json;

use crate::accounting::date_in_timezone;
use crate::actions::Action;
use crate::http::handlers::workspaces::{current_workspace, shared_workspace_props};
use crate::tenancy::with_workspace_context;

/// Something that a person picks by its name.
#[derive(Serialize, db::FromRow)]
struct Named<Id> {
    id: Id,
    name: String,
}

#[derive(Serialize)]
struct OfferedShop {
    id: Uuid,
    name: String,
    /// Its drawer, when that is one of the places.
    drawer_id: Option<Uuid>,
    /// The places that may pay a cost of this shop, its drawer first.
    places: Vec<Named<Uuid>>,
}

/// A shop as the blanks of `shop.save`, so that the card sends back what it got.
#[derive(Serialize, db::FromRow)]
struct LoadedShop {
    /// Not a blank: the card compares it with the shop that the door shows.
    updated_at: Timestamp,
    shop: String,
    name: String,
    colour: String,
    closes_at: String,
    open_days: String,
    drawer: bool,
    box_at_home: bool,
    gcash: bool,
    stays_in_drawer: String,
    who_closes: String,
}

/// The card "Add a cost". A page that is open already asks for JSON, and gets only the day.
pub async fn show(inertia: Inertia, request: Request) -> laravel::Result<Response> {
    let current = current_workspace(&request)?;
    let today = date_in_timezone(laravel::now().timestamp(), &current.workspace.timezone);
    if request.wants_json() {
        return Ok(Json(json!({ "today": today })).into_response());
    }
    let (ws_id, user_id, role) = (current.workspace.id, current.member.user_id, current.role);
    let (shops, people) = with_workspace_context(ws_id, Some(user_id), role, async move |_| {
        let people: Vec<Named<Uuid>> = db::query!(
            "SELECT id, name FROM parties
             WHERE workspace_id = {ws_id} AND is_active
             ORDER BY lower(name), id"
        )
        .select_as()
        .await?;
        Ok((offered_shops(ws_id).await?, people))
    })
    .await?;
    let (workspace, realtime) = shared_workspace_props(&current);
    Ok(inertia
        .render(
            "Today/Show",
            props! {
                workspace => workspace,
                realtime => realtime,
                canSave => Action::CostSave.listed().who.includes(role),
                canSetUpShops => Action::ShopSave.listed().who.includes(role),
                today => today,
                shops => shops,
                people => people,
            },
        )
        .with_view_data("page_language", lang::locale())
        .into_response())
}

/// The card of a shop.
pub async fn shop(inertia: Inertia, request: Request) -> laravel::Result<Page> {
    let current = current_workspace(&request)?;
    let (ws_id, user_id, role) = (current.workspace.id, current.member.user_id, current.role);
    let (shops, people) = with_workspace_context(ws_id, Some(user_id), role, async move |_| {
        // A person who left the business does not close the shop any more, so the blank is empty for them.
        let shops: Vec<LoadedShop> = db::query!(
            "SELECT s.updated_at, s.id::text AS shop, s.name, s.colour, to_char(s.closes_at, 'HH24:MI') AS closes_at, s.open_days,
                    s.drawer_place_id IS NOT NULL AS drawer, s.box_place_id IS NOT NULL AS box_at_home,
                    s.gcash_place_id IS NOT NULL AS gcash,
                    CASE WHEN s.stays_in_drawer = 0 THEN '' ELSE trim_scale(s.stays_in_drawer)::text END
                        AS stays_in_drawer,
                    COALESCE(m.user_id::text, '') AS who_closes
             FROM shops s
             LEFT JOIN workspace_members m ON m.workspace_id = s.workspace_id AND m.user_id = s.asks_user_id
             WHERE s.workspace_id = {ws_id} AND s.closed_on IS NULL
             ORDER BY lower(s.name), s.id"
        )
        .select_as()
        .await?;
        let people: Vec<Named<String>> = db::query!(
            "SELECT u.id::text AS id, u.name
             FROM workspace_members m
             JOIN users u ON u.id = m.user_id
             WHERE m.workspace_id = {ws_id}
             ORDER BY lower(u.name), u.id"
        )
        .select_as()
        .await?;
        Ok((shops, people))
    })
    .await?;
    let (workspace, realtime) = shared_workspace_props(&current);
    Ok(inertia
        .render(
            "Today/Shop",
            props! {
                workspace => workspace,
                realtime => realtime,
                canSave => Action::ShopSave.listed().who.includes(role),
                shops => shops,
                people => people,
            },
        )
        .with_view_data("page_language", lang::locale()))
}

/// Decided: a place is offered for a shop only when `cost.save` takes it: it is open, holds the currency of the business,
/// and is shared or the drawer that this shop has now. The price is that the rule stands here and in the door, so a test
/// asks the door about every place.
async fn offered_shops(workspace_id: Uuid) -> laravel::Result<Vec<OfferedShop>> {
    let shops: Vec<(Uuid, String, Option<Uuid>)> = db::query!(
        "SELECT id, name, drawer_place_id FROM shops
         WHERE workspace_id = {workspace_id} AND closed_on IS NULL
         ORDER BY lower(name), id"
    )
    .select_as()
    .await?;
    let places: Vec<(Uuid, Uuid, String)> = db::query!(
        "SELECT s.id, p.id, p.name
         FROM shops s
         JOIN workspaces w ON w.id = s.workspace_id
         JOIN financial_accounts p ON p.workspace_id = s.workspace_id
         JOIN accounts a ON a.workspace_id = p.workspace_id AND a.id = p.account_id
         WHERE s.workspace_id = {workspace_id} AND s.closed_on IS NULL
           AND p.is_active AND p.currency_code = w.functional_currency
           AND (p.shop_id IS NULL OR (p.shop_id = s.id AND p.id = s.drawer_place_id))
         ORDER BY p.shop_id IS NULL, a.account_number, p.id"
    )
    .select_as()
    .await?;
    let mut places_of: BTreeMap<Uuid, Vec<Named<Uuid>>> = BTreeMap::new();
    for (shop_id, id, name) in places {
        places_of.entry(shop_id).or_default().push(Named { id, name });
    }
    Ok(shops
        .into_iter()
        .map(|(id, name, drawer_id)| {
            let places = places_of.remove(&id).unwrap_or_default();
            OfferedShop {
                id,
                name,
                drawer_id: drawer_id.filter(|drawer_id| places.iter().any(|place| place.id == *drawer_id)),
                places,
            }
        })
        .collect())
}
