use laravel::auth::Authenticated;
use laravel::http::{IntoResponse, Method, Next, Redirect, Request, Response, middleware};

use crate::http::handlers::auth::stash_redirect;
use crate::http::handlers::email_verifications;
use crate::models::User;

/// Asks people to confirm their email address first, and remembers the page they wanted to open.
#[middleware]
pub async fn require_verified_email(
    Authenticated(user): Authenticated<User>,
    request: Request,
    next: Next,
) -> laravel::Result<Response> {
    if user.has_verified_email() {
        return Ok(next.run(request).await);
    }
    if request.expects_json() {
        laravel::abort!(403, "Confirm your email address first");
    }
    if *request.method() == Method::GET {
        stash_redirect(&request, Some(request.uri().path()));
    }
    Ok(Redirect::route(email_verifications::create, ()).into_response())
}
