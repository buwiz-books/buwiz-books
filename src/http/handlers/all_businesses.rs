//! The page of all businesses of a person. It only reads, and each business alone.

use std::collections::BTreeSet;

use laravel::auth::Authenticated;
use laravel::db;
use laravel::http::{IntoResponse, Json, Request, Response};
use laravel::inertia::{Inertia, props};
use laravel::lang;
use laravel::numeric::Decimal;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use laravel::time::civil::Time;
use serde::Serialize;
use serde_json::{Value, json};

use crate::actions::Action;
use crate::actions::answers::{self, Asks, Offered, Standing, Waiting};
use crate::actions::evening::{shop_today_and_its_end, start_of_day};
use crate::actions::receipts::{self, DayNow, StandingSave};
use crate::http::handlers::today::{day_of_the_cards, day_of_the_door, open_shops};
use crate::models::{User, WorkspaceRole};
use crate::tenancy::{with_admin_context, with_workspace_context};

/// How many lines about what happened a business has.
const MOST_LINES: i64 = 5;

#[derive(Clone, db::FromRow)]
struct MyBusiness {
    id: Uuid,
    name: String,
    slug: String,
    functional_currency: String,
    timezone: String,
    is_practice: bool,
    role: String,
}

/// What the line of a business says beside its number.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
enum State {
    /// Every open shop is saved, or has a rest day.
    Saved,
    /// A shop has no saved day yet. The number is of the other shops.
    Open,
    /// Every open shop has a rest day.
    Rest,
    NoShop,
    /// The business could not be read.
    NotLoaded,
}

#[derive(Serialize)]
struct BusinessLine {
    name: String,
    slug: String,
    currency: String,
    is_practice: bool,
    state: State,
    /// What its shops sold. Nothing while no day is saved.
    sold: Option<Decimal>,
}

/// Of the businesses with a number that are not for practice.
#[derive(Serialize)]
struct Together {
    sold: Decimal,
    currency: String,
    /// A business is still open or could not be read.
    is_so_far: bool,
}

/// A save of today that stands.
#[derive(Serialize)]
struct Happened {
    receipt_id: Uuid,
    slug: String,
    business: String,
    currency: String,
    action: &'static str,
    person: String,
    what: String,
    /// The account of an answer.
    account: Option<String>,
    /// The amount of a cost.
    amount: Option<Value>,
    at: Timestamp,
    may_undo: bool,
}

#[derive(Serialize)]
struct Asked {
    slug: String,
    business: String,
    accounts: Vec<Offered>,
    #[serde(flatten)]
    question: Waiting,
}

/// An answer that holds always, with the business that it is for.
#[derive(Serialize)]
struct Taught {
    slug: String,
    business: String,
    #[serde(flatten)]
    answer: Standing,
}

/// What one business gives to the page.
struct Read {
    state: State,
    sold: Option<Decimal>,
    day_ends_in: Option<u64>,
    happened: Vec<Happened>,
    /// The first question, and how many there are.
    question: Option<Asked>,
    questions: usize,
    taught: Vec<Taught>,
}

/// What waits for the person, for a page that is open already.
pub async fn at_hand(Authenticated(user): Authenticated<User>) -> laravel::Result<Response> {
    Ok(Json(answers::at_hand(user.id as i64).await?).into_response())
}

/// A page that is open already asks for JSON, and gets everything that it shows.
pub async fn index(
    inertia: Inertia,
    Authenticated(user): Authenticated<User>,
    request: Request,
) -> laravel::Result<Response> {
    let user_id = user.id as i64;
    let mut lines = Vec::new();
    let mut happened = Vec::new();
    let mut asked = Vec::new();
    let mut questions = 0;
    let mut taught = Vec::new();
    // The page asks again after an hour at the latest.
    let mut day_ends_in = 3600;
    for business in my_businesses(user_id).await? {
        let read = match read(user_id, &business).await {
            Ok(read) => read,
            Err(error) => {
                tracing::error!(workspace_id = %business.id, %error, "a business could not be read for its person");
                Read::not_loaded()
            }
        };
        day_ends_in = read.day_ends_in.unwrap_or(day_ends_in).min(day_ends_in);
        happened.extend(read.happened);
        asked.extend(read.question);
        questions += read.questions;
        taught.extend(read.taught);
        lines.push(BusinessLine {
            name: business.name,
            slug: business.slug,
            currency: business.functional_currency,
            is_practice: business.is_practice,
            state: read.state,
            sold: read.sold,
        });
    }
    happened.sort_by_key(|line| std::cmp::Reverse(line.at));
    // A question with an answer comes before one that only says something.
    asked.sort_by_key(|asked| asked.question.asks == Asks::Receipts);
    let question = asked.into_iter().next();
    let together = together(&lines);
    if request.wants_json() {
        return Ok(Json(json!({
            "day_ends_in": day_ends_in, "businesses": lines, "together": together, "happened": happened,
            "question": question, "questions": questions, "taught": taught,
        }))
        .into_response());
    }
    Ok(inertia
        .render(
            "Today/Index",
            props! {
                businesses => lines,
                together => together,
                happened => happened,
                question => question,
                questions => questions,
                taught => taught,
            },
        )
        .with_view_data("page_language", lang::locale())
        .into_response())
}

async fn my_businesses(user_id: i64) -> laravel::Result<Vec<MyBusiness>> {
    with_admin_context(async move || {
        db::query!(
            "SELECT w.id, w.name, w.slug, w.functional_currency, w.timezone, w.is_practice, wm.role
             FROM workspaces w
             INNER JOIN workspace_members wm ON wm.workspace_id = w.id
             WHERE wm.user_id = {user_id}
             ORDER BY w.created_at ASC, wm.created_at ASC, wm.id ASC"
        )
        .select_as()
        .await
    })
    .await
}

/// Decided: numbers are added only when all of them are in one currency, because the app knows no rate of today. The price
/// is that the sum goes away when a business with another currency saves its day.
fn together(lines: &[BusinessLine]) -> Option<Together> {
    let counted: Vec<&BusinessLine> = lines.iter().filter(|line| !line.is_practice).collect();
    let numbers: Vec<(&str, &Decimal)> = counted
        .iter()
        .filter_map(|line| Some((line.currency.as_str(), line.sold.as_ref()?)))
        .collect();
    let currencies: BTreeSet<&str> = numbers.iter().map(|(currency, _)| *currency).collect();
    let mut currencies = currencies.into_iter();
    let (Some(currency), None) = (currencies.next(), currencies.next()) else {
        return None;
    };
    Some(Together {
        sold: numbers.iter().map(|(_, sold)| *sold).sum::<Decimal>().normalized(),
        currency: currency.to_owned(),
        is_so_far: counted.iter().any(|line| match line.state {
            State::Open | State::NotLoaded => true,
            State::Saved | State::Rest | State::NoShop => false,
        }),
    })
}

impl Read {
    fn not_loaded() -> Self {
        Self {
            state: State::NotLoaded,
            sold: None,
            day_ends_in: None,
            happened: Vec::new(),
            question: None,
            questions: 0,
            taught: Vec::new(),
        }
    }
}

/// Decided: a business that can not be read in full says so and shows nothing else, because half of it would look like all
/// of it. The price is that one broken shop hides the other shops of its business.
async fn read(user_id: i64, business: &MyBusiness) -> laravel::Result<Read> {
    let workspace_id = business.id;
    let role: WorkspaceRole = business.role.parse().map_err(laravel::Error::msg)?;
    let timezone = &business.timezone;
    let (shops, days, day_ends_in, saves, waiting, accounts, standing) =
        with_workspace_context(workspace_id, Some(user_id), role, async move |_| {
            let shops = open_shops(workspace_id).await?;
            let (first_day, day_ends_in) = day_of_the_cards(&shops, timezone);
            let days: Vec<DayNow> = shops
                .iter()
                .map(|shop| {
                    let (day, _) = shop_today_and_its_end(timezone, shop);
                    let since = start_of_day(day, shop.day_ends_at, timezone);
                    DayNow {
                        shop: Some(shop.id),
                        day,
                        since,
                    }
                })
                .collect();
            let first_start = days.iter().map(|now| now.since).min();
            let other = DayNow {
                shop: None,
                day: first_day,
                since: first_start.unwrap_or_else(|| start_of_day(first_day, Time::midnight(), timezone)),
            };
            let saves = receipts::standing_today(workspace_id, &days, &other, MOST_LINES).await?;
            let waiting = answers::waiting(workspace_id, role).await?;
            let accounts = if waiting.is_empty() {
                Vec::new()
            } else {
                answers::offered_accounts(workspace_id).await?
            };
            Ok((
                shops,
                days,
                day_ends_in,
                saves,
                waiting,
                accounts,
                answers::standing(workspace_id, role).await?,
            ))
        })
        .await?;

    let (mut sold, mut is_open, mut is_rest) = (None::<Decimal>, false, false);
    for (shop, now) in shops.iter().zip(&days) {
        let shown = day_of_the_door(workspace_id, user_id, role, shop.id, now.day)
            .await?
            .map_err(laravel::Error::msg)?;
        match shown["state"].as_str() {
            Some("saved") => {
                let of_the_shop: Decimal = serde_json::from_value(shown["numbers"]["sold"].clone())?;
                sold = Some((sold.unwrap_or_default() + of_the_shop).normalized());
            }
            Some("open") => is_open = true,
            Some("rest") => is_rest = true,
            _ => return Err(laravel::Error::msg("The door gave a day without a state")),
        }
    }
    let state = match (is_open, &sold, is_rest) {
        (true, ..) => State::Open,
        (false, Some(_), _) => State::Saved,
        (false, None, true) => State::Rest,
        (false, None, false) => State::NoShop,
    };
    let questions = waiting.len();
    let question = waiting.into_iter().next().map(|question| Asked {
        slug: business.slug.clone(),
        business: business.name.clone(),
        accounts,
        question,
    });
    Ok(Read {
        state,
        sold,
        day_ends_in: Some(day_ends_in),
        happened: saves
            .into_iter()
            .filter_map(|save| happened(business, role, save))
            .collect(),
        question,
        questions,
        taught: standing
            .into_iter()
            .map(|answer| Taught {
                slug: business.slug.clone(),
                business: business.name.clone(),
                answer,
            })
            .collect(),
    })
}

/// The line about a save. An action that the app does not know any more has none.
fn happened(business: &MyBusiness, role: WorkspaceRole, save: StandingSave) -> Option<Happened> {
    let action = Action::find(&save.action, save.action_version)?;
    let blank = |name: &str| save.blanks[name].as_str().map(str::to_owned);
    let (what, amount) = match action {
        Action::DayClose | Action::DayFix | Action::DayRest | Action::StartNumbers => (save.shop, None),
        Action::CostSave => (blank("what"), Some(save.blanks["amount"].clone())),
        Action::ShopSave => (blank("name"), None),
        Action::QuestionAnswer => (save.learned, None),
        Action::DayShow | Action::Undo => return None,
    };
    let listed = action.listed();
    Some(Happened {
        receipt_id: save.id,
        slug: business.slug.clone(),
        business: business.name.clone(),
        currency: business.functional_currency.clone(),
        action: listed.name,
        person: save.person,
        what: what?,
        account: save.account,
        amount,
        at: save.created_at,
        may_undo: listed.taken_back.is_possible() && Action::Undo.listed().who.includes(role),
    })
}
