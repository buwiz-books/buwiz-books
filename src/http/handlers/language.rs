use laravel::auth::Authenticated;
use laravel::db;
use laravel::http::{Json, Redirect, Response};
use laravel::inertia::{Inertia, Page, props};
use laravel::lang;
use laravel::validation::{ValidRequest, Validate};
use serde::Deserialize;
use serde_json::json;

use super::phones::{knock_offer, phones_of};
use crate::http::json::{is_inertia, saved};
use crate::knock::every_shop_that_asks;
use crate::models::User;

#[derive(Deserialize, Validate)]
#[validate(authenticated)]
pub struct LanguageInput {
    #[validate(required, one_of(["en", "fil"]))]
    pub locale: String,
    pub back: Option<String>,
}

pub async fn show(Authenticated(user): Authenticated<User>, inertia: Inertia) -> laravel::Result<Page> {
    let user_id = user.id as i64;
    let phones = phones_of(user_id).await?;
    let knock = knock_offer(user_id, every_shop_that_asks(user_id).await?).await?;
    // Only a page in the simple frame has its texts in the language of the person.
    Ok(inertia
        .render("Account/Show", props! { phones => phones, knock => knock })
        .with_view_data("page_language", lang::locale()))
}

pub async fn update(
    Authenticated(user): Authenticated<User>,
    input: ValidRequest<LanguageInput>,
) -> laravel::Result<Response> {
    let (user_id, locale) = (user.id as i64, &input.locale);
    db::query!("UPDATE users SET locale = {locale}, updated_at = now() WHERE id = {user_id}")
        .update()
        .await?;

    let next_page = input.back.as_deref().filter(|path| is_path_of_this_app(path));
    Ok(saved(
        is_inertia(input.request()),
        Redirect::to(next_page.unwrap_or("/account")),
        Json(json!({ "locale": locale })),
    ))
}

/// Decided: only a path of this app is opened after the save, because the form could name any address. A browser sends
/// every other letter in its % form, so the price is that a path with a space or an accent written out goes to /account.
fn is_path_of_this_app(path: &str) -> bool {
    path.starts_with('/')
        && !path.contains("//")
        && !path.contains('\\')
        && path.bytes().all(|byte| byte.is_ascii_graphic())
}
