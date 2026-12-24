use laravel::auth::Auth;
use laravel::cookie::Cookie;
use laravel::http::{Next, Request, Response, middleware};

use crate::http::handlers::auth::sha256_hex;
use crate::models::User;

const COOKIE: &str = "known_browser";
const ACCOUNTS: usize = 5;

/// Whether someone was signed in here to the account with this address.
pub(crate) async fn is_known_browser(request: &Request, email: &str) -> laravel::Result<bool> {
    let Some(marks) = request.cookie(COOKIE) else {
        return Ok(false);
    };
    let user = User::query().filter(User::email.eq(email)).first().await?;
    Ok(user.is_some_and(|user| holds(&marks, &mark(&user))))
}

/// Remembers the last few accounts in this browser, also after signing out. Without a confirmed email, an account may
/// have been made by somebody else.
#[middleware]
pub async fn remember_known_browser(auth: Auth<User>, request: Request, next: Next) -> Response {
    let marks = request.cookie(COOKIE).unwrap_or_default();
    let response = next.run(request).await;
    let Ok(Some(user)) = auth.user().await else {
        return response;
    };
    let mark = mark(&user);
    if !user.has_verified_email() || holds(&marks, &mark) {
        return response;
    }

    let others = marks.split(',').filter(|other| !other.is_empty());
    let marks: Vec<&str> = [mark.as_str()].into_iter().chain(others).take(ACCOUNTS).collect();
    response.with_cookie(Cookie::new(COOKIE, marks.join(",")).forever())
}

/// A new password changes the mark, so it also shuts out browsers of people who used to know the old one.
fn mark(user: &User) -> String {
    sha256_hex(&format!("{}:{}", user.id, user.password.as_str()))
}

fn holds(marks: &str, mark: &str) -> bool {
    marks.split(',').any(|known| known == mark)
}
