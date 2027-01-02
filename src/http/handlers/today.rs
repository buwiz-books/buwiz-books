//! The page with the cards of the day. It only reads: every change goes through the door.

use std::collections::BTreeMap;

use laravel::db;
use laravel::http::{IntoResponse, Json, Request, Response};
use laravel::inertia::{Inertia, props};
use laravel::lang;
use laravel::numeric::Decimal;
use laravel::prelude::Query;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use laravel::time::civil::Date;
use serde::Serialize;
use serde_json::{Value, json};

use crate::accounting::{date_in_timezone, seconds_until_next_date};
use crate::actions::answers::known_costs;
use crate::actions::door::{self, Act, Answer, Answers};
use crate::actions::evening::{shop_today_and_its_end, takes_day};
use crate::actions::kinds::{Filled, Kind, name_key};
use crate::actions::{Action, paper_rules};
use crate::http::handlers::workspaces::{current_workspace, shared_workspace_props};
use crate::models::{PlaceKind, Shop, WorkspaceRole};
use crate::tenancy::{CurrentWorkspace, with_workspace_context};
use crate::words::ask_ai;
use crate::words::names::{Names, Place, PlaceSort};

#[derive(Serialize, db::FromRow)]
pub(super) struct Named<Id> {
    id: Id,
    name: String,
}

#[laravel::query]
pub struct TodayQuery {
    /// As the address has them, whatever somebody wrote there.
    pub shop: Option<String>,
    /// The day to close or to look at. Empty is the day of the shop.
    pub day: Option<String>,
}

#[derive(Serialize)]
struct OfferedPlace {
    id: Uuid,
    name: String,
    /// Whether a closing takes a number for it.
    takes_money: bool,
    is_wallet: bool,
    #[serde(skip)]
    kind: PlaceKind,
}

/// A person whom a card can name.
#[derive(Serialize)]
pub(super) struct OfferedPerson {
    id: Uuid,
    name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    namesake: Option<Namesake>,
}

/// What the list of people says beside a name, and the day on which the person was added. Only for two people whose names
/// are the same for the door.
#[derive(Serialize)]
struct Namesake {
    kind: String,
    contact: Option<String>,
    added_on: Date,
}

/// The evening that the page shows. It has no number of the drawer, so that the person counts first.
#[derive(Serialize)]
struct Evening {
    shop: Uuid,
    day: Date,
    /// As `day.show` says: open, saved or rest. It is unknown when `day.show` refuses.
    state: Value,
    /// The sentence of the door when the state is unknown.
    #[serde(skip_serializing_if = "Option::is_none")]
    why: Option<String>,
    /// What the one invoice for the small sales of a saved day says, where the country of the business wants one.
    one_invoice: Option<Decimal>,
    /// The save that this is the state of. Only a saved day has one.
    receipt_id: Option<Uuid>,
    /// The day that the shop has now, by the clock of the door.
    shop_today: Date,
}

#[derive(Serialize)]
pub(super) struct OfferedShop {
    id: Uuid,
    name: String,
    /// Its drawer, when that is one of the places.
    drawer_id: Option<Uuid>,
    has_drawer: bool,
    has_box: bool,
    #[serde(skip)]
    box_id: Option<Uuid>,
    /// The places that may pay a cost of this shop, its drawer first.
    places: Vec<OfferedPlace>,
}

/// The evening of a shop and the card "Add a cost". A page that is open already asks for JSON, and gets everything that it
/// shows of the business.
pub async fn show(inertia: Inertia, Query(asked): Query<TodayQuery>, request: Request) -> laravel::Result<Response> {
    let current = current_workspace(&request)?;
    let timezone = current.workspace.timezone.clone();
    let (ws_id, user_id, role) = (current.workspace.id, current.member.user_id, current.role);
    let (can_save, can_close) = [Action::CostSave, Action::DayClose]
        .map(|action| action.listed().who.includes(role))
        .into();
    let ((today, day_ends_in), asked_for, shops, people) =
        with_workspace_context(ws_id, Some(user_id), role, async move |_| {
            let open_shops = open_shops(ws_id).await?;
            // Before the evening, so that a day that ends meanwhile is asked for again at once.
            let day = day_of_the_cards(&open_shops, &timezone);
            let asked_for = evening_of_the_address(ws_id, &timezone, &open_shops, &asked).await?;
            // Only the cards offer people, so a role without a card gets none.
            let people = if can_save || can_close {
                offered_people(ws_id, &timezone).await?
            } else {
                Vec::new()
            };
            Ok((day, asked_for, offered_shops(ws_id).await?, people))
        })
        .await?;
    let evening = match asked_for {
        Some(asked_for) => Some(evening(&current, asked_for).await?),
        None => None,
    };
    if request.wants_json() {
        return Ok(Json(json!({
            "today": today, "day_ends_in": day_ends_in, "shops": shops, "people": people, "evening": evening,
        }))
        .into_response());
    }
    let can_say = can_close && ask_ai::is_on(ws_id).await?;
    let (workspace, realtime) = shared_workspace_props(&current);
    Ok(inertia
        .render(
            "Today/Show",
            props! {
                workspace => workspace,
                realtime => realtime,
                canSave => can_save,
                canClose => can_close,
                // Without a model that passed the exam there is no box for a sentence, only the boxes for the numbers.
                canSay => can_say,
                canSetUpShops => Action::ShopSave.listed().who.includes(role),
                today => today,
                shops => shops,
                people => people,
                evening => evening,
            },
        )
        .with_view_data("page_language", lang::locale())
        .into_response())
}

/// Decided: only people with the same name come with what tells them apart, because a phone in the shop needs no contact of
/// the others. The price is one more look at the names here.
pub(super) async fn offered_people(workspace_id: Uuid, timezone: &str) -> laravel::Result<Vec<OfferedPerson>> {
    let people: Vec<(Uuid, String, String, Option<String>, Timestamp)> = db::query!(
        "SELECT id, name, party_type, NULLIF(concat_ws(' · ', NULLIF(email, ''), NULLIF(phone, '')), ''), created_at
         FROM parties
         WHERE workspace_id = {workspace_id} AND is_active
         ORDER BY lower(name), id"
    )
    .select_as()
    .await?;
    let mut with_name: BTreeMap<String, usize> = BTreeMap::new();
    for (_, name, ..) in &people {
        *with_name.entry(name_key(name)).or_default() += 1;
    }
    let offered = people.into_iter().map(|(id, name, kind, contact, created_at)| {
        let namesake = (with_name[&name_key(&name)] > 1).then(|| Namesake {
            kind,
            contact,
            added_on: date_in_timezone(created_at, timezone),
        });
        OfferedPerson { id, name, namesake }
    });
    Ok(offered.collect())
}

/// Everybody and everything that a sentence about this shop can name: what the cards of the page offer, and the words of
/// costs that the app knows or was taught.
pub(super) async fn names_of_shop(workspace_id: Uuid, timezone: &str, shop_id: Uuid) -> laravel::Result<Names<Uuid>> {
    let people = offered_people(workspace_id, timezone).await?;
    let shop = offered_shops(workspace_id)
        .await?
        .into_iter()
        .find(|shop| shop.id == shop_id);
    let shop = shop.ok_or_else(|| laravel::Error::msg("An open shop is offered"))?;
    let (drawer_id, box_id) = (shop.drawer_id, shop.box_id);
    let places = shop.places.into_iter().map(|OfferedPlace { id, name, kind, .. }| {
        let sort = match kind {
            _ if drawer_id == Some(id) => PlaceSort::Drawer,
            _ if box_id == Some(id) => PlaceSort::Box,
            PlaceKind::Ewallet => PlaceSort::Wallet,
            PlaceKind::Bank => PlaceSort::Bank,
            PlaceKind::CreditCard => PlaceSort::Card,
            PlaceKind::Cash | PlaceKind::Other => PlaceSort::Other,
        };
        Place { id, name, sort }
    });
    Ok(Names {
        people: people.into_iter().map(|person| (person.id, person.name)).collect(),
        places: places.collect(),
        costs: known_costs(workspace_id).await?,
    })
}

pub(super) async fn open_shops(workspace_id: Uuid) -> laravel::Result<Vec<Shop>> {
    Shop::query()
        .filter(Shop::workspace_id.eq(workspace_id))
        .filter(Shop::closed_on.is_null())
        .get()
        .await
}

/// An evening that the door can show.
struct AskedFor {
    shop_id: Uuid,
    day: Date,
    shop_today: Date,
}

/// Decided: a business with more shops than one shows an evening only when its address names the shop, because a count in
/// the wrong shop is found late. The price is one tap more for its person.
///
/// Decided: an address with a shop or a day that the door would not take has no evening, as one with an unknown shop, and
/// the rest of the page is there. The reason is that another day than the one in the address would be closed by mistake.
/// The price is that the page does not say what is wrong with the address.
async fn evening_of_the_address(
    workspace_id: Uuid,
    timezone: &str,
    shops: &[Shop],
    asked: &TodayQuery,
) -> laravel::Result<Option<AskedFor>> {
    let (Ok(shop), Ok(day)) = (Kind::Shop.check(&json!(asked.shop)), Kind::Day.check(&json!(asked.day))) else {
        return Ok(None);
    };
    let shop = match (shop, shops) {
        (Some(id), shops) => shops.iter().find(|shop| Filled::Id(shop.id) == id),
        (None, [only]) => Some(only),
        (None, _) => None,
    };
    let Some(shop) = shop else {
        return Ok(None);
    };
    let (shop_today, _) = shop_today_and_its_end(timezone, shop);
    let day = match day {
        Some(Filled::Day(day)) if takes_day(workspace_id, timezone, shop, day).await? => day,
        Some(_) => return Ok(None),
        None => shop_today,
    };
    Ok(Some(AskedFor {
        shop_id: shop.id,
        day,
        shop_today,
    }))
}

/// One day of a shop as `day.show` gives it, or the sentence of the door when it does not show that day.
pub(super) async fn day_of_the_door(
    workspace_id: Uuid,
    user_id: i64,
    role: WorkspaceRole,
    shop_id: Uuid,
    day: Date,
) -> laravel::Result<Result<Value, String>> {
    let blanks = json!({ "shop": shop_id, "day": day });
    let look = Act {
        action: Action::DayShow.listed().name.into(),
        version: Action::DayShow.listed().version,
        repeat_key: "the-page-today".into(),
        save: false,
        seen_hash: None,
        blanks: blanks.as_object().cloned().unwrap_or_default(),
        answers: Answers::default(),
    };
    match door::knock(workspace_id, user_id, role, look).await? {
        Answer::Shown { shown } => Ok(Ok(shown)),
        Answer::Refused { why, .. } => Ok(Err(why)),
        Answer::Ready { .. }
        | Answer::Done { .. }
        | Answer::AlreadyDone { .. }
        | Answer::AlreadyTakenBack { .. }
        | Answer::NeedsBlank { .. }
        | Answer::Question { .. } => Err(laravel::Error::msg("The door gave no day to show")),
    }
}

/// Decided: the state of the day comes from `day.show`, so that the page and the door have one rule for it. The price is
/// a second transaction for each page.
///
/// Decided: a day that the door does not show is unknown, because only a day with a receipt is saved. The price is that
/// the page has to ask again.
async fn evening(current: &CurrentWorkspace, asked_for: AskedFor) -> laravel::Result<Evening> {
    let AskedFor {
        shop_id,
        day,
        shop_today,
    } = asked_for;
    let (workspace_id, user_id) = (current.workspace.id, current.member.user_id);
    let shown = day_of_the_door(workspace_id, user_id, current.role, shop_id, day).await?;
    let (state, why, one_invoice, receipt_id) = match shown {
        Ok(shown) => {
            let sold: Option<Decimal> = serde_json::from_value(shown["numbers"]["sold"].clone())?;
            let country = current.workspace.country_code.as_deref();
            let currency = &current.workspace.functional_currency;
            let one_invoice = sold.filter(|sold| paper_rules::needs_one_invoice(country, currency, day, sold));
            let receipt_id = serde_json::from_value(shown["receipt_id"].clone())?;
            (shown["state"].clone(), None, one_invoice, receipt_id)
        }
        Err(why) => (json!("unknown"), Some(why), None, None),
    };
    Ok(Evening {
        shop: shop_id,
        day,
        state,
        why,
        one_invoice,
        receipt_id,
        shop_today,
    })
}

/// The day that a card fills in, and the seconds until the day of a shop changes.
///
/// Decided: it is the earliest "today" of the open shops, by the clock of the door, so that the door takes it for each of
/// them. The price is that a shop whose day began already starts on the day before while another one is still open.
///
/// Decided: every page with the day of a shop takes its seconds from here, because its cards would else stay on a day that
/// is over. The price is that a page with more shops asks at the end of each of their days.
pub(super) fn day_of_the_cards(shops: &[Shop], timezone: &str) -> (Date, u64) {
    let days = shops.iter().map(|shop| shop_today_and_its_end(timezone, shop));
    let earliest = days.reduce(|(day, end), (other_day, other_end)| (day.min(other_day), end.min(other_end)));
    earliest.unwrap_or_else(|| {
        let now = laravel::now().timestamp();
        (date_in_timezone(now, timezone), seconds_until_next_date(now, timezone))
    })
}

/// Decided: a place is offered for a shop only when `cost.save` takes it: it is open, holds the currency of the business,
/// and is shared or the drawer that this shop has now. The price is that the rule stands here and in the door, so a test
/// asks the door about every place. The same test asks `day.close` which of them take money.
pub(super) async fn offered_shops(workspace_id: Uuid) -> laravel::Result<Vec<OfferedShop>> {
    let shops: Vec<(Uuid, String, Option<Uuid>, Option<Uuid>)> = db::query!(
        "SELECT id, name, drawer_place_id, box_place_id FROM shops
         WHERE workspace_id = {workspace_id} AND closed_on IS NULL
         ORDER BY lower(name), id"
    )
    .select_as()
    .await?;
    let places: Vec<(Uuid, Uuid, String, String, bool)> = db::query!(
        "SELECT s.id, p.id, p.name, p.account_kind, p.shop_id IS NOT NULL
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
    let mut places_of: BTreeMap<Uuid, Vec<OfferedPlace>> = BTreeMap::new();
    for (shop_id, id, name, kind, is_drawer) in places {
        let kind: PlaceKind = kind.parse()?;
        let (holds_money, is_wallet) = match kind {
            PlaceKind::Ewallet => (true, true),
            PlaceKind::Bank | PlaceKind::Cash => (true, false),
            PlaceKind::CreditCard | PlaceKind::Other => (false, false),
        };
        places_of.entry(shop_id).or_default().push(OfferedPlace {
            id,
            name,
            takes_money: holds_money && !is_drawer,
            is_wallet,
            kind,
        });
    }
    Ok(shops
        .into_iter()
        .map(|(id, name, drawer_id, box_id)| {
            let places = places_of.remove(&id).unwrap_or_default();
            OfferedShop {
                id,
                name,
                drawer_id: drawer_id.filter(|drawer_id| places.iter().any(|place| place.id == *drawer_id)),
                has_drawer: drawer_id.is_some(),
                has_box: box_id.is_some(),
                box_id,
                places,
            }
        })
        .collect())
}
