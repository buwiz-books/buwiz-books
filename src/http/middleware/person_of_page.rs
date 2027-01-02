use laravel::auth::Authenticated;
use laravel::http::{Next, Request, Response, middleware};

use crate::models::User;

/// The ID of the person that the page was made for.
const PERSON: &str = "x-books-person";

/// Decided: a card is saved only by the person it was made for, because another tab can sign in somebody else while the
/// page stays open. A request without the person is refused too. The price is that only the pages of cards may ask here.
#[middleware]
pub async fn require_person_of_page(
    Authenticated(user): Authenticated<User>,
    request: Request,
    next: Next,
) -> laravel::Result<Response> {
    // A visit opens the page, which then is the one of the person who is signed in.
    let opens_a_page = request.method().is_safe() && !request.wants_json();
    if !opens_a_page && request.header(PERSON) != Some(user.id.to_string().as_str()) {
        laravel::abort!(401, "Authentication required");
    }
    Ok(next.run(request).await)
}
