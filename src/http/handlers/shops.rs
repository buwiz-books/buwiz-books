//! The page with the card of a shop and the card of its first numbers. It only reads: every change goes through the door.

use laravel::db;
use laravel::http::{IntoResponse, Json, Request, Response};
use laravel::inertia::{Inertia, props};
use laravel::lang;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use laravel::time::civil::Date;
use serde::Serialize;
use serde_json::{Value, json};

use super::today::{Named, OfferedPerson, OfferedShop, day_of_the_cards, offered_people, offered_shops, open_shops};
use crate::actions::evening::shop_today_and_its_end;
use crate::actions::{Action, start_numbers};
use crate::http::handlers::workspaces::{current_workspace, shared_workspace_props};
use crate::models::Shop;
use crate::tenancy::with_workspace_context;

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

/// The first numbers of a shop that stand now.
#[derive(Serialize)]
struct LoadedStart {
    shop: Uuid,
    /// The day that the shop has now, by the clock of the door.
    shop_today: Date,
    /// The save that stands. The card compares it with the one that the door shows.
    receipt: Option<Uuid>,
    /// The blanks of that save.
    blanks: Option<Value>,
}

/// What the cards of the first numbers show and offer. Empty for a role that has no such card.
#[derive(Default, Serialize)]
struct FirstNumbers {
    starts: Vec<LoadedStart>,
    /// The shops with their places of money, as the page Today has them.
    shops: Vec<OfferedShop>,
    people: Vec<OfferedPerson>,
}

async fn first_numbers(workspace_id: Uuid, timezone: &str, open_shops: &[Shop]) -> laravel::Result<FirstNumbers> {
    let mut starts = Vec::new();
    for shop in open_shops {
        let (shop_today, _) = shop_today_and_its_end(timezone, shop);
        let (receipt, blanks) = match start_numbers::standing(workspace_id, shop.id).await? {
            Some(standing) => (Some(standing.id), Some(standing.blanks)),
            None => (None, None),
        };
        starts.push(LoadedStart {
            shop: shop.id,
            shop_today,
            receipt,
            blanks,
        });
    }
    Ok(FirstNumbers {
        starts,
        shops: offered_shops(workspace_id).await?,
        people: offered_people(workspace_id, timezone).await?,
    })
}

async fn people_who_can_close(workspace_id: Uuid) -> laravel::Result<Vec<Named<String>>> {
    db::query!(
        "SELECT u.id::text AS id, u.name
         FROM workspace_members m
         JOIN users u ON u.id = m.user_id
         WHERE m.workspace_id = {workspace_id}
         ORDER BY lower(u.name), u.id"
    )
    .select_as()
    .await
}

/// The cards of a shop. A page that is open already asks for JSON, and gets the shops, the people who can close
/// them, the first numbers, and when the day of a shop ends.
pub async fn show(inertia: Inertia, request: Request) -> laravel::Result<Response> {
    let current = current_workspace(&request)?;
    let (ws_id, user_id, role) = (current.workspace.id, current.member.user_id, current.role);
    let timezone = current.workspace.timezone.clone();
    let (can_save, can_start) = [Action::ShopSave, Action::StartNumbers]
        .map(|action| action.listed().who.includes(role))
        .into();
    let (day_ends_in, shops, people, first) = with_workspace_context(ws_id, Some(user_id), role, async move |_| {
        let open_shops = open_shops(ws_id).await?;
        // Before the days, so that a day that ends meanwhile is asked for again at once.
        let (_, day_ends_in) = day_of_the_cards(&open_shops, &timezone);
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
        // Decided: a list that only a card offers is empty for a role without that card, because the page data holds only
        // what the person may use. The price is that a person with a new role loads the page again.
        let people = if can_save { people_who_can_close(ws_id).await? } else { Vec::new() };
        let first = if can_start { first_numbers(ws_id, &timezone, &open_shops).await? } else { FirstNumbers::default() };
        Ok((day_ends_in, shops, people, first))
    })
    .await?;
    if request.wants_json() {
        return Ok(
            Json(json!({ "day_ends_in": day_ends_in, "shops": shops, "people": people, "first": first }))
                .into_response(),
        );
    }
    let (workspace, realtime) = shared_workspace_props(&current);
    Ok(inertia
        .render(
            "Today/Shop",
            props! {
                workspace => workspace,
                realtime => realtime,
                canSave => can_save,
                shops => shops,
                people => people,
                canStart => can_start,
                first => first,
            },
        )
        .with_view_data("page_language", lang::locale())
        .into_response())
}
