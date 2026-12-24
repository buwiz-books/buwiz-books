use laravel::auth::Auth;
use laravel::cookie::Cookie;
use laravel::http::{Next, Request, Response, middleware};

use crate::http::handlers::auth::sha256_hex;
use crate::models::User;

const COOKIE: &str = "known_browser";
const ACCOUNTS: usize = 5;

/// The mark of the account with this address, if someone was signed in to it here.
pub(crate) async fn known_mark(request: &Request, email: &str) -> laravel::Result<Option<String>> {
    let Some(marks) = request.cookie(COOKIE) else {
        return Ok(None);
    };
    let user = User::query().filter(User::email.eq(email)).first().await?;
    Ok(user.map(|user| mark(&user)).filter(|mark| holds(&marks, mark)))
}

/// Remembers the last few accounts in this browser, also after signing out.
#[middleware]
pub async fn remember_known_browser(auth: Auth<User>, request: Request, next: Next) -> Response {
    let marks = request.cookie(COOKIE).unwrap_or_default();
    let response = next.run(request).await;
    let Ok(Some(user)) = auth.user().await else {
        return response;
    };
    let mark = mark(&user);
    if holds(&marks, &mark) {
        return response;
    }

    let others = marks.split(',').filter(|other| !other.is_empty());
    let marks: Vec<&str> = [mark.as_str()].into_iter().chain(others).take(ACCOUNTS).collect();
    response.with_cookie(Cookie::new(COOKIE, marks.join(",")).forever())
}

/// A new password changes the mark, so it also shuts out browsers of people who used to know the old one. When somebody
/// else signed up with the address, its owner's first code or link replaces their password.
fn mark(user: &User) -> String {
    sha256_hex(&format!("{}:{}", user.id, user.password.as_str()))
}

fn holds(marks: &str, mark: &str) -> bool {
    marks.split(',').any(|known| known == mark)
}
