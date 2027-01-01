//! The page with the card of a shop. It only reads: every change goes through the door.

use laravel::db;
use laravel::http::{IntoResponse, Json, Request, Response};
use laravel::inertia::{Inertia, props};
use laravel::lang;
use laravel::time::Timestamp;
use serde::Serialize;
use serde_json::json;

use super::today::Named;
use crate::accounting::seconds_until_next_date;
use crate::actions::Action;
use crate::http::handlers::workspaces::{current_workspace, shared_workspace_props};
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

/// The card of a shop. A page that is open already asks for JSON, and gets the shops, the people who can close
/// them, and when the day of the business ends.
pub async fn show(inertia: Inertia, request: Request) -> laravel::Result<Response> {
    let current = current_workspace(&request)?;
    let day_ends_in = seconds_until_next_date(laravel::now().timestamp(), &current.workspace.timezone);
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
    if request.wants_json() {
        return Ok(Json(json!({ "day_ends_in": day_ends_in, "shops": shops, "people": people })).into_response());
    }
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
        .with_view_data("page_language", lang::locale())
        .into_response())
}
