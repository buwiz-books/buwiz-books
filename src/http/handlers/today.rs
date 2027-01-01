//! The page with the cards of the day. It only reads: every change goes through the door.

use std::collections::BTreeMap;

use laravel::db;
use laravel::http::{IntoResponse, Json, Request, Response};
use laravel::inertia::{Inertia, props};
use laravel::lang;
use laravel::str::Uuid;
use laravel::time::civil::Date;
use serde::Serialize;
use serde_json::json;

use crate::accounting::{date_in_timezone, seconds_until_next_date};
use crate::actions::Action;
use crate::actions::evening::shop_today_and_its_end;
use crate::http::handlers::workspaces::{current_workspace, shared_workspace_props};
use crate::models::Shop;
use crate::tenancy::with_workspace_context;

#[derive(Serialize, db::FromRow)]
pub(super) struct Named<Id> {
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

/// The card "Add a cost". A page that is open already asks for JSON, and gets everything that it shows of the business.
pub async fn show(inertia: Inertia, request: Request) -> laravel::Result<Response> {
    let current = current_workspace(&request)?;
    let timezone = current.workspace.timezone.clone();
    let (ws_id, user_id, role) = (current.workspace.id, current.member.user_id, current.role);
    let ((today, day_ends_in), shops, people) = with_workspace_context(ws_id, Some(user_id), role, async move |_| {
        let people: Vec<Named<Uuid>> = db::query!(
            "SELECT id, name FROM parties
             WHERE workspace_id = {ws_id} AND is_active
             ORDER BY lower(name), id"
        )
        .select_as()
        .await?;
        Ok((
            day_of_the_cards(ws_id, &timezone).await?,
            offered_shops(ws_id).await?,
            people,
        ))
    })
    .await?;
    if request.wants_json() {
        return Ok(
            Json(json!({ "today": today, "day_ends_in": day_ends_in, "shops": shops, "people": people }))
                .into_response(),
        );
    }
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

/// The day that a card fills in, and the seconds until the day of a shop changes.
///
/// Decided: it is the earliest "today" of the open shops, by the clock of the door, so that the door takes it for each of
/// them. The price is that a shop whose day began already starts on the day before while another one is still open.
async fn day_of_the_cards(workspace_id: Uuid, timezone: &str) -> laravel::Result<(Date, u64)> {
    let shops: Vec<Shop> = Shop::query()
        .filter(Shop::workspace_id.eq(workspace_id))
        .filter(Shop::closed_on.is_null())
        .get()
        .await?;
    let days = shops.iter().map(|shop| shop_today_and_its_end(timezone, shop));
    let earliest = days.reduce(|(day, end), (other_day, other_end)| (day.min(other_day), end.min(other_end)));
    Ok(earliest.unwrap_or_else(|| {
        let now = laravel::now().timestamp();
        (date_in_timezone(now, timezone), seconds_until_next_date(now, timezone))
    }))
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
