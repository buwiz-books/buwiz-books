use laravel::http::{Next, Request, Response, middleware};
use laravel::lang;

use crate::models::User;

/// The language the person picked, else the one of the browser, else English.
#[middleware]
pub async fn set_request_language(request: Request, next: Next) -> laravel::Result<Response> {
    let person: Option<User> = request.user().await?;
    let picked = person.and_then(|person| person.locale);
    lang::set_locale(picked.unwrap_or_else(|| request.preferred_locale()));

    Ok(next.run(request).await)
}
