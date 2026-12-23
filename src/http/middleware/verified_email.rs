use laravel::auth::Authenticated;
use laravel::http::{IntoResponse, Next, Redirect, Request, Response, middleware};

use crate::http::handlers::email_verifications;
use crate::models::User;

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
    Ok(Redirect::route(email_verifications::create, ()).into_response())
}
