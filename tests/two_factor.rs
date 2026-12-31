use app::mail::{EmailOtpMailable, PasswordLinkMailable, TwoFactorChange, TwoFactorChangedMailable};
use app::models::User;
use laravel::auth::TwoFactorCredentials;
use laravel::mail::{self, MailFake};
use laravel::model::create;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

#[path = "support/password_links.rs"]
mod password_links;
use password_links::wait_for_links;

const PAGE: &str = "/account/two-factor";
const CHALLENGE: &str = "/two-factor-challenge";

async fn enrolled() -> laravel::Result<(User, TwoFactorCredentials)> {
    let credentials = TwoFactorCredentials::generate()?;
    let user = create!(User::factory() { two_factor: &credentials }).await?;
    Ok((user, credentials))
}

async fn post(app: &Application, browser: Option<&TestResponse>, path: &str, body: Value) -> TestResponse {
    let request = app
        .post(path)
        .header("X-Inertia", "true")
        .header("X-Requested-With", "XMLHttpRequest");
    let request = match browser {
        Some(browser) => request.with_cookies_from(browser),
        None => request,
    };
    request
        .json(body)
        .header("Accept", "text/html, application/xhtml+xml")
        .await
}

async fn give_password(app: &Application, user: &User) -> TestResponse {
    post(
        app,
        None,
        "/login",
        json!({ "email": user.email, "password": "password", "remember": true }),
    )
    .await
}

async fn is_signed_in(app: &Application, browser: &TestResponse) -> bool {
    app.get("/auth/me")
        .header("Accept", "application/json")
        .with_cookies_from(browser)
        .await
        .status()
        == 200
}

/// What the page of a new password link sends.
async fn new_password(app: &Application, mail: &MailFake, user: &User) -> Value {
    let links = mail.queued::<PasswordLinkMailable>().len();
    app.post("/forgot-password")
        .json(json!({ "email": user.email }))
        .await
        .assert_ok();
    wait_for_links(mail, links + 1).await;
    let url = mail
        .queued::<PasswordLinkMailable>()
        .last()
        .expect("an email")
        .mailable()
        .url
        .clone();
    let token = url.rsplit('/').next().unwrap().split('?').next().unwrap();
    json!({
        "token": token,
        "email": user.email,
        "password": "a-new-password",
        "password_confirmation": "a-new-password",
    })
}

#[laravel::test]
async fn an_app_is_paired_with_its_first_code(app: Application) -> laravel::Result<()> {
    let mail = mail::fake();
    let user = User::factory().create().await?;
    let elsewhere = give_password(&app, &user).await;

    app.get(PAGE)
        .acting_as(&user)
        .await
        .assert_redirect_to("/confirm-password");
    let setup = app
        .post(PAGE)
        .header("X-Inertia", "true")
        .header("X-Requested-With", "XMLHttpRequest")
        .header("Accept", "text/html")
        .acting_as(&user)
        .password_confirmed()
        .await;
    let page = app
        .get(PAGE)
        .acting_as(&user)
        .password_confirmed()
        .with_cookies_from(&setup)
        .header("X-Inertia", "true")
        .await;
    page.assert_inertia()
        .component("Account/TwoFactor")
        .equals("recoveryCodes", Value::Null);
    assert!(
        page.json()["props"]["setup"]["qr_code"]
            .as_str()
            .unwrap()
            .contains("<svg")
    );
    let confirm = async |code: String| {
        app.patch(PAGE)
            .acting_as(&user)
            .password_confirmed()
            .with_cookies_from(&setup)
            .form([("code", code)])
            .await
    };
    confirm("no code".into()).await.assert_invalid(&["code"]);
    assert!(!User::find_or_fail(user.id).await?.has_two_factor());

    assert!(mail.queued::<TwoFactorChangedMailable>().is_empty());

    let code = setup.two_factor_code();
    let as_the_app_shows_it = format!("{} {}", &code[..3], &code[3..]);
    confirm(as_the_app_shows_it).await.assert_redirect_to(PAGE);
    assert!(mail.queued::<TwoFactorChangedMailable>()[0].has_to(&user.email));
    let user = User::find_or_fail(user.id).await?;
    assert_eq!(user.two_factor.as_ref().expect("credentials").recovery_codes().len(), 8);
    assert!(!is_signed_in(&app, &elsewhere).await);
    Ok(())
}

#[laravel::test]
async fn an_unconfirmed_address_cannot_turn_it_on(app: Application) -> laravel::Result<()> {
    let user = User::factory().unverified().create().await?;
    app.post(PAGE)
        .header("X-Inertia", "true")
        .header("X-Requested-With", "XMLHttpRequest")
        .header("Accept", "text/html")
        .acting_as(&user)
        .password_confirmed()
        .await
        .assert_redirect_to("/verify-email");
    Ok(())
}

#[laravel::test]
async fn a_password_an_email_code_and_a_password_link_all_ask_for_the_second_code(
    app: Application,
) -> laravel::Result<()> {
    let mail = mail::fake();
    let (user, credentials) = enrolled().await?;

    let by_password = give_password(&app, &user).await;

    app.post("/auth/otp/request")
        .json(json!({ "email": user.email }))
        .await
        .assert_ok();
    let code = mail
        .sent::<EmailOtpMailable>()
        .last()
        .expect("an email")
        .mailable()
        .code
        .clone();
    let by_email = post(
        &app,
        None,
        "/login/otp/verify",
        json!({ "email": user.email, "code": code }),
    )
    .await;

    let body = new_password(&app, &mail, &user).await;
    let by_link = post(&app, None, "/reset-password", body).await;

    for browser in [&by_password, &by_email, &by_link] {
        browser.assert_redirect_to(CHALLENGE);
        assert!(!is_signed_in(&app, browser).await);
    }
    let wrong = post(&app, Some(&by_link), CHALLENGE, json!({ "code": "no code" })).await;
    wrong.assert_invalid(&["code"]);

    let code = credentials.current_code();
    let signed_in = post(&app, Some(&by_link), CHALLENGE, json!({ "code": code })).await;
    signed_in.assert_redirect_to("/workspaces/create");
    assert!(is_signed_in(&app, &signed_in).await);
    Ok(())
}

#[laravel::test]
async fn a_remembered_email_code_still_asks_for_the_second_code(app: Application) -> laravel::Result<()> {
    let mail = mail::fake();
    let (user, credentials) = enrolled().await?;
    app.post("/login/otp")
        .json(json!({ "email": user.email }))
        .await
        .assert_ok();
    let code = mail.sent::<EmailOtpMailable>()[0].mailable().code.clone();
    let body = json!({ "email": user.email, "code": code, "remember": true });
    let asked = post(&app, None, "/login/otp/verify", body).await;
    asked
        .assert_redirect_to(CHALLENGE)
        .assert_cookie_missing("remember_web");
    assert!(!is_signed_in(&app, &asked).await);

    let code = credentials.current_code();
    let signed_in = post(&app, Some(&asked), CHALLENGE, json!({ "code": code })).await;
    app.travel(3.hours());
    assert!(is_signed_in(&app, &signed_in).await);
    Ok(())
}

#[laravel::test]
async fn a_recovery_code_works_once_and_returns_to_the_page(app: Application) -> laravel::Result<()> {
    let (user, credentials) = enrolled().await?;
    let recovery = credentials.recovery_codes()[0].to_string();

    let guest = app.get("/login?redirect=/invitations/from-a-friend").await;
    let body = json!({ "email": user.email, "password": "password" });
    let asked = post(&app, Some(&guest), "/login", body).await;
    post(&app, Some(&asked), CHALLENGE, json!({ "code": recovery }))
        .await
        .assert_redirect_to("/invitations/from-a-friend");

    let asked = give_password(&app, &user).await;
    post(&app, Some(&asked), CHALLENGE, json!({ "code": recovery }))
        .await
        .assert_invalid(&["code"]);
    Ok(())
}

#[laravel::test]
async fn codes_are_limited_and_a_finished_sign_in_forgets_the_tries(app: Application) -> laravel::Result<()> {
    app.freeze_time();
    let (user, credentials) = enrolled().await?;
    for _ in 0..12 {
        let asked = give_password(&app, &user).await;
        asked.assert_redirect_to(CHALLENGE);
        app.travel(30.seconds());
        post(
            &app,
            Some(&asked),
            CHALLENGE,
            json!({ "code": credentials.current_code() }),
        )
        .await
        .assert_redirect_to("/workspaces/create");
    }

    let asked = give_password(&app, &user).await;
    for _ in 0..10 {
        app.travel(15.seconds());
        post(&app, Some(&asked), CHALLENGE, json!({ "code": "no code" }))
            .await
            .assert_invalid(&["code"]);
    }
    app.travel(1.minutes());
    let refused = post(&app, Some(&asked), CHALLENGE, json!({ "code": "no code" })).await;
    refused.assert_status(429);
    Ok(())
}

#[laravel::test]
async fn an_expired_challenge_starts_over(app: Application) -> laravel::Result<()> {
    app.freeze_time();
    let (user, credentials) = enrolled().await?;
    let asked = give_password(&app, &user).await;
    app.travel(11.minutes());
    post(
        &app,
        Some(&asked),
        CHALLENGE,
        json!({ "code": credentials.current_code() }),
    )
    .await
    .assert_redirect_to("/login");
    app.get(CHALLENGE).await.assert_redirect_to("/login");
    Ok(())
}

#[laravel::test]
async fn it_can_be_turned_off_by_its_owner_or_by_the_operator(app: Application) -> laravel::Result<()> {
    let mail = mail::fake();
    let (user, credentials) = enrolled().await?;
    let codes = credentials.recovery_codes().to_vec();
    app.delete(PAGE)
        .header("X-Inertia", "true")
        .header("X-Requested-With", "XMLHttpRequest")
        .header("Accept", "text/html")
        .acting_as(&user)
        .await
        .assert_redirect_to("/confirm-password");

    app.post(format!("{PAGE}/recovery-codes"))
        .acting_as(&user)
        .password_confirmed()
        .await
        .assert_redirect_to(PAGE);
    let user = User::find_or_fail(user.id).await?;
    assert_ne!(user.two_factor.as_ref().unwrap().recovery_codes().to_vec(), codes);

    app.delete(PAGE)
        .header("X-Inertia", "true")
        .header("X-Requested-With", "XMLHttpRequest")
        .header("Accept", "text/html")
        .acting_as(&user)
        .password_confirmed()
        .await
        .assert_redirect_to(PAGE);
    assert!(!User::find_or_fail(user.id).await?.has_two_factor());
    let told: Vec<_> = mail
        .queued::<TwoFactorChangedMailable>()
        .iter()
        .map(|email| email.mailable().change)
        .collect();
    assert_eq!(told, [TwoFactorChange::CodesReplaced, TwoFactorChange::TurnedOff]);

    let (user, _) = enrolled().await?;
    app.command(&format!("two-factor:reset {}", user.email))
        .await
        .assert_successful();
    assert!(
        mail.queued::<TwoFactorChangedMailable>()
            .last()
            .unwrap()
            .has_to(&user.email)
    );
    give_password(&app, &user)
        .await
        .assert_redirect_to("/workspaces/create");
    app.command(&format!("two-factor:reset {}", user.email))
        .await
        .assert_failed();
    Ok(())
}

#[laravel::test]
async fn a_new_password_keeps_a_known_browser_apart_from_the_tries_of_strangers(
    app: Application,
) -> laravel::Result<()> {
    let mail = mail::fake();
    app.freeze_time();
    let (user, credentials) = enrolled().await?;
    let asked = give_password(&app, &user).await;
    let known = post(
        &app,
        Some(&asked),
        CHALLENGE,
        json!({ "code": credentials.current_code() }),
    )
    .await;
    app.post("/auth/logout")
        .with_cookies_from(&known)
        .json(json!({}))
        .await
        .assert_ok();

    let stranger = give_password(&app, &user).await;
    for _ in 0..10 {
        app.travel(15.seconds());
        post(&app, Some(&stranger), CHALLENGE, json!({ "code": "no code" }))
            .await
            .assert_invalid(&["code"]);
    }
    app.travel(1.minutes());

    for (browser, answer) in [(Some(&known), 303), (None, 429)] {
        let body = new_password(&app, &mail, &user).await;
        let saved = post(&app, browser, "/reset-password", body).await;
        saved.assert_redirect_to(CHALLENGE);
        let code = json!({ "code": credentials.current_code() });
        post(&app, Some(&saved), CHALLENGE, code).await.assert_status(answer);
    }
    Ok(())
}

#[laravel::test]
async fn codes_refused_within_a_minute_do_not_use_up_the_hour(app: Application) -> laravel::Result<()> {
    app.freeze_time();
    let (user, credentials) = enrolled().await?;
    let asked = give_password(&app, &user).await;
    for answer in [302, 302, 302, 302, 302, 429, 429, 429, 429, 429] {
        post(&app, Some(&asked), CHALLENGE, json!({ "code": "no code" }))
            .await
            .assert_status(answer);
    }
    app.travel(61.seconds());
    let code = json!({ "code": credentials.current_code() });
    post(&app, Some(&asked), CHALLENGE, code)
        .await
        .assert_redirect_to("/workspaces/create");
    Ok(())
}

#[laravel::test]
async fn a_stranger_cannot_use_up_the_minute_of_a_known_browser(app: Application) -> laravel::Result<()> {
    app.freeze_time();
    let (user, credentials) = enrolled().await?;
    let asked = give_password(&app, &user).await;
    let code = json!({ "code": credentials.recovery_codes()[0].to_string() });
    let known = post(&app, Some(&asked), CHALLENGE, code).await;
    app.post("/auth/logout")
        .with_cookies_from(&known)
        .json(json!({}))
        .await
        .assert_ok();

    let stranger = give_password(&app, &user).await;
    for _ in 0..10 {
        app.travel(15.seconds());
        post(&app, Some(&stranger), CHALLENGE, json!({ "code": "no code" }))
            .await
            .assert_invalid(&["code"]);
    }
    app.travel(1.minutes());
    for _ in 0..6 {
        post(&app, Some(&stranger), CHALLENGE, json!({ "code": "no code" }))
            .await
            .assert_status(429);
    }

    let body = json!({ "email": user.email, "password": "password" });
    let asked = post(&app, Some(&known), "/login", body).await;
    // The answer sets only the cookies that changed.
    app.post(CHALLENGE)
        .with_cookies_from(&known)
        .with_cookies_from(&asked)
        .json(json!({ "code": credentials.current_code() }))
        .await
        .assert_ok();
    Ok(())
}

#[laravel::test]
async fn cancelling_an_old_setup_does_not_turn_it_off(app: Application) -> laravel::Result<()> {
    let (user, _) = enrolled().await?;
    app.delete(format!("{PAGE}/setup"))
        .acting_as(&user)
        .password_confirmed()
        .await
        .assert_redirect_to(PAGE);
    assert!(User::find_or_fail(user.id).await?.has_two_factor());

    let user = User::factory().create().await?;
    let started = app.post(PAGE).acting_as(&user).password_confirmed().await;
    let cancelled = app
        .delete(format!("{PAGE}/setup"))
        .acting_as(&user)
        .password_confirmed()
        .with_cookies_from(&started)
        .await;
    cancelled.assert_redirect_to(PAGE);
    app.get(PAGE)
        .acting_as(&user)
        .password_confirmed()
        .with_cookies_from(&cancelled)
        .header("X-Inertia", "true")
        .await
        .assert_inertia()
        .equals("setup", Value::Null);
    Ok(())
}
