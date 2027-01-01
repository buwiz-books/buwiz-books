use laravel::auth::Authenticated;
use laravel::db;
use laravel::http::{Json, Redirect, Response};
use laravel::inertia::{Inertia, Page, props};
use laravel::lang;
use laravel::validation::{ValidRequest, Validate};
use serde::Deserialize;
use serde_json::json;

use crate::http::json::{is_inertia, saved};
use crate::models::User;

#[derive(Deserialize, Validate)]
#[validate(authenticated)]
pub struct LanguageInput {
    #[validate(required, one_of(["en", "fil"]))]
    pub locale: String,
    /// The path of the page that the person is on.
    pub back: Option<String>,
}

pub async fn show(inertia: Inertia) -> Page {
    // Only a page in the simple frame has its texts in the language of the person.
    inertia
        .render("Account/Show", props! {})
        .with_view_data("page_language", lang::locale())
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
