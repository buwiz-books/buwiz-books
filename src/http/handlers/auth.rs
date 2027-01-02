use std::sync::OnceLock;
use std::time::Duration;

use laravel::auth::{Auth, Authenticated};
use laravel::cache;
use laravel::db;
use laravel::errors::Errors;
use laravel::hash::{self, Password};
use laravel::http::{IntoResponse, Json, Redirect, Request, Response, StatusCode, header};
use laravel::inertia::{self, Inertia, props};
use laravel::model::create;
use laravel::prelude::{DatabaseRules, Query};
use laravel::rate_limit::Limit;
use laravel::str;
use laravel::task;
use laravel::validation::{InvalidInput, Rule, Rules, ValidRequest, Validate, invalid};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::account_limit::{AccountAction, AccountLimit};
use crate::http::handlers::email_verification_codes;
use crate::http::handlers::phones::leave_phone;
use crate::http::json::{is_inertia, saved};
use crate::mail::EmailOtpMailable;
use crate::models::{EmailOtpCode, User};
use crate::sign_up;
use crate::tenancy::with_admin_context;

#[laravel::query]
pub struct AuthPageQuery {
    #[serde(default)]
    pub redirect: Option<String>,
}

#[derive(Deserialize, Validate)]
#[validate(anyone, rules = Self::rules)]
pub struct RegisterInput {
    #[validate(required, max_length(120), not_regex(r"\p{Cc}"))]
    pub name: String,
    #[transform(lowercase)]
    #[validate(required, email)]
    pub email: String,
    #[validate(required, min_length(8), confirmed)]
    pub password: Password,
    #[serde(default)]
    pub redirect: Option<String>,
    /// Decided once by `rules`, for the rules and the handler.
    #[serde(skip)]
    may_open_account: OnceLock<bool>,
}

#[derive(Validate)]
struct Address {
    #[validate(required, email)]
    email: String,
}

impl RegisterInput {
    /// While only invited people come in, an address that can't open an account gets one answer from `register`,
    /// whether it is known or not.
    async fn rules(&self, _request: &Request, rules: Rules) -> laravel::Result<Rules> {
        let address = Address {
            email: self.email.clone(),
        };
        // The rules of the field refuse such an address, and only a valid one is looked up.
        if address.validate().await.is_err() {
            return Ok(rules);
        }
        if sign_up::is_open() {
            let _ = self.may_open_account.set(true);
            return Ok(rules.field("email", [Rule::unique(User::email)]));
        }
        let has_account = sign_up::has_account(&self.email).await?;
        let may_open_account = sign_up::may_open_account(&self.email).await?;
        let _ = self.may_open_account.set(may_open_account && !has_account);
        Ok(rules)
    }
}

#[derive(Deserialize, Validate)]
#[validate(anyone)]
pub struct LoginInput {
    #[transform(lowercase)]
    #[validate(required, email)]
    pub email: String,
    #[validate(required)]
    pub password: Password,
    #[serde(default)]
    pub remember: bool,
    #[serde(default)]
    pub redirect: Option<String>,
}

#[derive(Deserialize, Validate)]
#[validate(anyone)]
pub struct OtpRequestInput {
    #[transform(lowercase)]
    #[validate(required, email)]
    pub email: String,
}

#[derive(Deserialize, Validate)]
#[validate(anyone)]
pub struct OtpVerifyInput {
    #[transform(lowercase)]
    #[validate(required, email)]
    pub email: String,
    #[validate(required, min_length(6), max_length(6))]
    pub code: String,
    #[serde(default)]
    #[validate(max_length(120), not_regex(r"\p{Cc}"))]
    pub name: Option<String>,
    #[serde(default)]
    pub remember: bool,
    #[serde(default)]
    pub redirect: Option<String>,
}

#[derive(Serialize)]
struct AuthUserResponse {
    id: u64,
    name: String,
    email: String,
}

fn sanitize_redirect(raw: Option<&str>) -> Option<String> {
    let trimmed = raw?.trim();
    if trimmed.starts_with('/')
        && !trimmed.starts_with("//")
        && !trimmed.contains('\\')
        && !trimmed.chars().any(|c| c.is_control())
    {
        Some(trimmed.to_string())
    } else {
        None
    }
}

pub(crate) fn stash_redirect(request: &Request, redirect: Option<&str>) {
    if let Some(safe) = sanitize_redirect(redirect)
        && let Ok(session) = request.session()
    {
        session.put("auth.redirect", safe);
    }
}

pub(crate) fn take_redirect(request: &Request, explicit: Option<&str>) -> Option<String> {
    if let Some(safe) = sanitize_redirect(explicit) {
        if let Ok(session) = request.session() {
            session.forget("auth.redirect");
        }
        return Some(safe);
    }
    let session = request.session().ok()?;
    let stored: Option<String> = session.get("auth.redirect");
    session.forget("auth.redirect");
    sanitize_redirect(stored.as_deref())
}

/// Remembers the page behind a guest's refused save, picture or file. Signing in can't return to such a request, only
/// to its page. The framework remembers the pages that a guest asks for.
pub(crate) fn remember_pages_of_refused_requests(errors: &mut Errors) {
    errors.respond(|response, error, request| {
        let sent_to_sign_in = error.status() == StatusCode::UNAUTHORIZED && response.status().is_redirection();
        if sent_to_sign_in && let Ok(session) = request.session() {
            if request.method().is_safe() && workspace_of_file(request.path()).is_none() {
                session.forget("auth.refused_page");
            } else if let Some(page) = referring_workspace_page(request) {
                session.put("auth.refused_page", page);
            }
        }
        response
    });
}

fn referring_workspace_page(request: &Request) -> Option<String> {
    let referer = request.header("referer")?;
    let page = sanitize_redirect(referer.strip_prefix(&request.origin()))?;
    page.starts_with("/w/").then_some(page)
}

/// The start page of the workspace, when the address answers with a file instead of a page.
fn workspace_of_file(address: &str) -> Option<String> {
    let path = address.split(['?', '#']).next()?;
    let (slug, rest) = path.strip_prefix("/w/")?.split_once('/')?;
    let is_file = rest == "transactions/export.csv"
        || rest.ends_with("/statement-document")
        || rest.contains("/statement-pages/")
        || (rest.starts_with("ingestion/artifacts/") && rest.ends_with("/bytes"));
    is_file.then(|| format!("/w/{slug}"))
}

#[laravel::auth::page(login)]
pub async fn show_login(
    inertia: Inertia,
    Query(q): Query<AuthPageQuery>,
    request: Request,
) -> laravel::Result<Response> {
    stash_redirect(&request, q.redirect.as_deref());
    Ok(inertia
        .render(
            "Auth/Login",
            props! {
                otpSent => false,
                otpEmail => "",
                initialTab => "password",
            },
        )
        .into_response())
}

/// Asks for the code that this browser requested. Whether an address has a code that still works stays unknown here,
/// because anyone can request one for any address.
pub async fn show_login_code(inertia: Inertia, request: Request) -> laravel::Result<Response> {
    let session = request.session()?;
    let Some(email) = session.get::<String>("auth.code_email") else {
        session.reflash();
        return Ok(see_other("/login"));
    };
    Ok(inertia
        .render(
            "Auth/Login",
            props! {
                otpSent => true,
                otpEmail => email,
                initialTab => "otp",
            },
        )
        .into_response())
}

pub async fn show_register(
    inertia: Inertia,
    Query(q): Query<AuthPageQuery>,
    request: Request,
) -> laravel::Result<Response> {
    stash_redirect(&request, q.redirect.as_deref());
    Ok(inertia.render("Auth/Register", props! {}).into_response())
}

#[laravel::auth::page(home)]
pub async fn home(Authenticated(user): Authenticated<User>) -> laravel::Result<Response> {
    Ok(see_other(start_page(user.id as i64).await?))
}

/// Decided: a person with two or more businesses opens the page of all of them, also when one is only for practice, because
/// no business is the first one there. The price is one tap more for who works in only one of them.
async fn start_page(user_id: i64) -> laravel::Result<String> {
    Ok(match first_two_businesses(user_id).await?.as_slice() {
        [] => "/workspaces/create".to_string(),
        [(slug, true)] => format!("/w/{slug}/today"),
        [(slug, false)] => format!("/w/{slug}"),
        [_, _, ..] => "/today".to_string(),
    })
}

pub(crate) fn see_other(location: impl Into<String>) -> Response {
    (StatusCode::SEE_OTHER, [(header::LOCATION, location.into())]).into_response()
}

/// The slugs of two businesses of the person at most, and whether each has an open shop.
async fn first_two_businesses(user_id: i64) -> laravel::Result<Vec<(String, bool)>> {
    with_admin_context(async move || {
        db::query!(
            "SELECT w.slug, EXISTS(SELECT 1 FROM shops s WHERE s.workspace_id = w.id AND s.closed_on IS NULL)
             FROM workspaces w
             INNER JOIN workspace_members wm ON wm.workspace_id = w.id
             WHERE wm.user_id = {user_id}
             LIMIT 2"
        )
        .select_as()
        .await
    })
    .await
}

pub async fn register(auth: Auth<User>, input: ValidRequest<RegisterInput>) -> laravel::Result<Response> {
    let is_inertia = input.request().headers().contains_key("x-inertia");
    if input.may_open_account.get() != Some(&true) {
        invalid!(email => sign_up::SIGN_UP_REFUSED);
    }
    let created = create!(User {
        name: &input.name,
        email: &input.email,
        password: &input.password,
    })
    .await;
    let user = match created {
        // Somebody else can take the address between the rules and here.
        Err(error) if db::is_unique_violation(&error) => {
            let refusal = if sign_up::is_open() {
                "The email has already been taken."
            } else {
                sign_up::SIGN_UP_REFUSED
            };
            invalid!(email => refusal);
        }
        created => created?,
    };

    auth.login(&user).await?;

    // The account exists by now, so a failed email is no failed sign-up. The next page can send another code.
    if let Err(error) = email_verification_codes::send(&user, input.request()).await {
        laravel::report(error);
    }

    if is_inertia {
        stash_redirect(input.request(), input.redirect.as_deref());
        return Ok(see_other("/verify-email"));
    }

    Ok((
        StatusCode::CREATED,
        Json(json!({
            "user": AuthUserResponse {
                id: user.id,
                name: user.name,
                email: user.email,
            }
        })),
    )
        .into_response())
}

pub async fn login(auth: Auth<User>, input: ValidRequest<LoginInput>) -> laravel::Result<Response> {
    stash_redirect(input.request(), input.redirect.as_deref());
    let limit = AccountLimit::count(AccountAction::TryPassword, &input.email, input.request()).await?;
    let user = auth
        .attempt(&input.email, &input.password)
        .remember(input.remember)
        // The route's limit for each network. The framework's default of 5 would refuse tries that `limit` allows.
        .throttle(Limit::per_minute(10))
        .await?;
    limit.clear().await?;

    signed_in(&user, input.request(), input.redirect.as_deref()).await
}

pub(crate) async fn signed_in(user: &User, request: &Request, redirect: Option<&str>) -> laravel::Result<Response> {
    if is_inertia(request) {
        let refused_page = request.session()?.pull("auth.refused_page");
        if let Some(path) = take_redirect(request, redirect).or(refused_page) {
            return Ok(see_other(workspace_of_file(&path).unwrap_or(path)));
        }

        let intended = Redirect::intended(home, ()).into_response();
        let intended = intended
            .headers()
            .get(header::LOCATION)
            .and_then(|address| address.to_str().ok())
            .unwrap_or_default();
        let path = intended.strip_prefix(&request.origin()).unwrap_or(intended);
        if let Some(workspace) = workspace_of_file(path) {
            return Ok(see_other(workspace));
        }
        return match sanitize_redirect(Some(path)) {
            // A guest can ask for any address. A full page load also works for one that is no Inertia page.
            Some(path) if path != "/home" => Ok(inertia::location(path)?.into_response()),
            _ => Ok(see_other(start_page(user.id as i64).await?)),
        };
    }

    Ok(Json(json!({
        "user": AuthUserResponse {
            id: user.id,
            name: user.name.clone(),
            email: user.email.clone(),
        }
    }))
    .into_response())
}

#[laravel::input]
struct SignOut {
    /// The address that the browser of this phone held for knocks.
    phone: Option<String>,
}

/// Decided: nothing about the phone stops a sign-out, because the person wants to leave. The price is that a phone which
/// was not taken off the list stays there until its service says that the address is gone.
pub async fn logout(auth: Auth<User>, request: Request) -> laravel::Result<Response> {
    let is_inertia = request.headers().contains_key("x-inertia");
    if let Ok(SignOut { phone: Some(address) }) = request.parse()
        && let Some(user) = auth.user().await?
        && let Err(error) = leave_phone(user.id as i64, address).await
    {
        laravel::report(error);
    }
    auth.logout().await?;
    inertia::clear_history()?;
    if is_inertia {
        return Ok(see_other("/login"));
    }
    Ok(Json(json!({ "ok": true })).into_response())
}

pub async fn me(auth: Auth<User>) -> laravel::Result<Json<Value>> {
    let Some(user) = auth.user().await? else {
        laravel::abort!(401, "Authentication required");
    };

    Ok(Json(json!({
        "user": AuthUserResponse {
            id: user.id,
            name: user.name,
            email: user.email,
        }
    })))
}

const RESTARTING: &str = "Books is restarting. Try again in a moment.";

pub async fn request_otp(input: ValidRequest<OtpRequestInput>) -> laravel::Result<Response> {
    let is_inertia = input.request().headers().contains_key("x-inertia");
    let email = input.email.trim().to_lowercase();
    AccountLimit::count(AccountAction::SendCode, &email, input.request()).await?;
    let status = if sign_up::is_open() {
        EmailOtpCode::send(&email, EmailOtpMailable::new).await?;
        format!("We sent a 6-digit code to {email}.")
    } else {
        let address = email.clone();
        // In the background, where who the address is gets looked up, so the request does the same work for everybody.
        // Only a server that is stopping refuses it.
        if task::background(async move { send_sign_in_code(&address, EmailOtpCode::MAIL_LIMIT).await }).is_err() {
            return Ok(saved(
                is_inertia,
                Redirect::back().with_errors(InvalidInput::new().with("email", RESTARTING)),
                (StatusCode::SERVICE_UNAVAILABLE, Json(json!({ "message": RESTARTING }))),
            ));
        }
        format!("If {email} can sign in here, we've sent a 6-digit code to it.")
    };

    if is_inertia {
        input.request().session()?.put("auth.code_email", &email);
        return Ok(Redirect::to("/login/otp").with("status", status).into_response());
    }

    Ok(Json(json!({
        "sent": true,
        "expires_in_minutes": EmailOtpCode::LIFETIME_MINUTES
    }))
    .into_response())
}

/// Emails a sign-in code to an address that may get one. While a code is on its way there, that one is enough.
pub async fn send_sign_in_code(email: &str, mail_limit: Duration) -> laravel::Result<()> {
    if !sign_up::may_get_code(email).await? {
        return Ok(());
    }
    let sending = cache::lock(&format!("sign-in-code:{email}"), EmailOtpCode::SEND_LOCK)?;
    if !sending.acquire().await? {
        return Ok(());
    }
    let sent = EmailOtpCode::send_within(mail_limit, email, EmailOtpMailable::new).await;
    let released = sending.release().await;
    sent?;
    released?;
    Ok(())
}

pub async fn verify_otp(auth: Auth<User>, input: ValidRequest<OtpVerifyInput>) -> laravel::Result<Response> {
    let is_inertia = input.request().headers().contains_key("x-inertia");
    let email = input.email.trim().to_lowercase();
    if !EmailOtpCode::redeem(&email, input.code.trim()).await? {
        if is_inertia {
            // The page for the code needs the address to show the error, also when the last session has ended.
            input.request().session()?.put("auth.code_email", &email);
        }
        return Err(InvalidInput::new().with("code", EmailOtpCode::REFUSED).into());
    }

    let user = if let Some(existing) = user_by_email(&email).await? {
        existing
    } else {
        // An invitation can end between the request for a code and its use.
        if !sign_up::may_open_account(&email).await? {
            if is_inertia {
                input.request().session()?.put("auth.code_email", &email);
            }
            invalid!(code => sign_up::INVITATION_NEEDED);
        }
        let display_name = input
            .name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| email.split('@').next().unwrap_or("User").to_string());
        let random_pw = hash::make(str::random(32)).await?;
        let created = db::query!(
            "INSERT INTO users (name, email, email_verified_at, password, created_at, updated_at)
             VALUES ({display_name}, {email}, now(), {random_pw}, now(), now())
             ON CONFLICT (email) DO NOTHING
             RETURNING id, name, email, email_verified_at, password, remember_token, two_factor, locale, last_workspace_id, created_at, updated_at"
        )
        .insert_returning_as::<User>()
        .await?;
        match created {
            Some(created) => created,
            // The address was registered at the same moment, and the code opens that account.
            None => user_by_email(&email)
                .await?
                .ok_or_else(|| laravel::Error::msg("Failed to create user via OTP"))?,
        }
    };
    let user = with_confirmed_email(user).await?;

    stash_redirect(input.request(), input.redirect.as_deref());
    auth.login(&user).with_two_factor().remember(input.remember).await?;
    signed_in(&user, input.request(), input.redirect.as_deref()).await
}

async fn user_by_email(email: &str) -> laravel::Result<Option<User>> {
    db::query!(
        "SELECT id, name, email, email_verified_at, password, remember_token, two_factor, locale, last_workspace_id, created_at, updated_at
         FROM users
         WHERE email = {email}"
    )
    .select_one_as()
    .await
}

/// The user after a code proved that the mailbox is theirs.
async fn with_confirmed_email(user: User) -> laravel::Result<User> {
    if user.email_verified_at.is_some() {
        return Ok(user);
    }
    // Invalidate any password or remember token set before mailbox ownership was proved. The session
    // is tied to the stored password, so sign in with the updated user.
    let (id, rotated_pw) = (user.id as i64, hash::make(str::random(32)).await?);
    db::query!(
        "UPDATE users
         SET email_verified_at = now(),
             password = {rotated_pw},
             remember_token = NULL,
             updated_at = now()
         WHERE id = {id}
         RETURNING id, name, email, email_verified_at, password, remember_token, two_factor, locale, last_workspace_id, created_at, updated_at"
    )
    .update_returning_as()
    .await?
    .ok_or_else(|| laravel::Error::msg("Failed to verify user via OTP"))
}

pub fn sha256_hex(input: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(input.as_bytes());
    hex::encode(hasher.finalize())
}
