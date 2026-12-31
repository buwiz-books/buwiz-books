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

    Ok(saved(
        is_inertia(input.request()),
        Redirect::to("/account"),
        Json(json!({ "locale": locale })),
    ))
}
