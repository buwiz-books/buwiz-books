use std::time::Duration;

use app::mail::PasswordLinkMailable;
use app::models::User;
use laravel::db;
use laravel::http::client;
use laravel::mail::{self, MailFake};
use laravel::task;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

#[path = "support/password_links.rs"]
mod password_links;
use password_links::wait_for_links;

const NEW_PASSWORD: &str = "a-new-password";

/// Sends JSON from one of many networks, with the cookies of a browser if there is one.
async fn post(
    app: &Application,
    network: u8,
    browser: Option<&TestResponse>,
    path: &str,
    body: &Value,
) -> TestResponse {
    let request = app.post(path).with_ip([203, 0, 113, network]);
    let request = match browser {
        Some(browser) => request.with_cookies_from(browser),
        None => request,
    };
    request.json(body).await
}

async fn sign_in(app: &Application, browser: Option<&TestResponse>, email: &str, password: &str) -> TestResponse {
    let body = json!({ "email": email, "password": password, "remember": true });
    post(app, 200, browser, "/auth/login", &body).await
}

async fn sign_out(app: &Application, browser: &TestResponse) {
    post(app, 200, Some(browser), "/auth/logout", &json!({}))
        .await
        .assert_ok();
}

fn wait_in_minutes(refused: &TestResponse) -> i64 {
    refused.assert_status(429);
    let seconds: Option<i64> = refused.header("retry-after").and_then(|seconds| seconds.parse().ok());
    (seconds.expect("a time to wait") + 59) / 60
}

/// Asks for a password link, and returns its path from the email.
async fn ask_for_link(app: &Application, mail: &MailFake, email: &str) -> String {
    let links = mail.queued::<PasswordLinkMailable>().len();
    post(app, 200, None, "/forgot-password", &json!({ "email": email }))
        .await
        .assert_ok();
    wait_for_links(mail, links + 1).await;
    newest_link(mail, email)
}

fn newest_link(mail: &MailFake, email: &str) -> String {
    let queued = mail.queued::<PasswordLinkMailable>();
    let last = queued.last().expect("an email with a link");
    assert!(last.has_to(email));
    let url = &last.mailable().url;
    let path = url.strip_prefix(&laravel::config().app.url).expect("a link to APP_URL");
    path.to_string()
}

async fn open(app: &Application, browser: Option<&TestResponse>, link: &str) -> TestResponse {
    let request = app.get(link).header("X-Inertia", "true");
    match browser {
        Some(browser) => request.with_cookies_from(browser).await,
        None => request.await,
    }
}

/// Saves a password on the page of a link, the way the browser does.
async fn save_password(
    app: &Application,
    browser: Option<&TestResponse>,
    link: &str,
    password: [&str; 2],
) -> TestResponse {
    let page = open(app, browser, link).await;
    page.assert_inertia().component("Auth/ResetPassword");
    let props = &page.json()["props"];
    let request = app
        .post("/reset-password")
        .header("X-Inertia", "true")
        .header("X-Requested-With", "XMLHttpRequest")
        .from(link);
    let request = match browser {
        Some(browser) => request.with_cookies_from(browser),
        None => request,
    };
    request
        .json(json!({
            "token": props["token"],
            "email": props["email"],
            "password": password[0],
            "password_confirmation": password[1],
        }))
        .header("Accept", "text/html, application/xhtml+xml")
        .await
}

async fn is_signed_in(app: &Application, browser: &TestResponse) -> bool {
    app.get("/auth/me").with_cookies_from(browser).await.status() == 200
}

#[laravel::test]
async fn one_network_can_use_all_ten_tries_of_an_account(app: Application) -> laravel::Result<()> {
    app.freeze_time();
    let user = User::factory().create().await?;
    let wrong = json!({ "email": user.email, "password": "wrong" });
    for _ in 0..9 {
        post(&app, 1, None, "/auth/login", &wrong).await.assert_status(422);
    }
    post(
        &app,
        1,
        None,
        "/auth/login",
        &json!({ "email": user.email, "password": "password" }),
    )
    .await
    .assert_ok();
    Ok(())
}

#[laravel::test]
async fn passwords_are_limited_by_account_whatever_the_network(app: Application) -> laravel::Result<()> {
    app.freeze_time();
    let user = User::factory().create().await?;
    let wrong = |email: &str| json!({ "email": email, "password": "wrong" });
    for email in [user.email.as_str(), "nobody@books.test"] {
        for network in 1..=10 {
            post(&app, network, None, "/auth/login", &wrong(email))
                .await
                .assert_status(422);
        }
        let refused = sign_in(&app, None, &email.to_uppercase(), "password").await;
        assert_eq!(wait_in_minutes(&refused), 6, "ten tries, then one every 6 minutes");
    }

    // Each sign-in also forgets the tries of the day, or the last round would reach their limit of 30.
    for _ in 0..2 {
        app.travel(6.minutes());
        sign_in(&app, None, &user.email, "password").await.assert_ok();
        for network in 1..=10 {
            post(&app, network, None, "/auth/login", &wrong(&user.email))
                .await
                .assert_status(422);
        }
    }
    Ok(())
}

#[laravel::test]
async fn a_stranger_cannot_use_up_the_limits_of_a_known_browser(app: Application) -> laravel::Result<()> {
    let _mail = mail::fake();
    app.freeze_time();
    let people = User::factory().count(3).create().await?;
    let known = sign_in(&app, None, &people[0].email, "password").await;
    sign_out(&app, &known).await;
    let known = sign_in(&app, Some(&known), &people[1].email, "password").await;
    sign_out(&app, &known).await;
    let known_to_someone_else = sign_in(&app, None, &people[2].email, "password").await;

    for person in &people[..2] {
        for path in ["/auth/login", "/auth/otp/request", "/forgot-password"] {
            let mut body = json!({ "email": person.email, "password": "wrong" });
            for network in 1..=10 {
                let tried = post(&app, network, None, path, &body).await;
                assert_ne!(tried.status(), 429, "{path} from network {network}");
            }
            body["password"] = json!("password");
            for stranger in [None, Some(&known_to_someone_else)] {
                post(&app, 11, stranger, path, &body).await.assert_status(429);
            }
            post(&app, 12, Some(&known), path, &body).await.assert_ok();
        }
    }
    Ok(())
}

#[laravel::test]
async fn a_password_link_sets_the_password_and_signs_in(app: Application) -> laravel::Result<()> {
    let mail = mail::fake();
    let user = User::factory().create().await?;
    let other_browser = sign_in(&app, None, &user.email, "password").await;

    let link = ask_for_link(&app, &mail, &user.email).await;
    open(&app, None, &link)
        .await
        .assert_inertia()
        .component("Auth/ResetPassword")
        .equals("email", &user.email);
    for refused in [["short", "short"], [NEW_PASSWORD, "something else"]] {
        save_password(&app, None, &link, refused)
            .await
            .assert_redirect_to(&link)
            .assert_invalid(&["password"]);
    }

    let this_browser = save_password(&app, None, &link, [NEW_PASSWORD; 2]).await;
    this_browser
        .assert_redirect_to("/workspaces/create")
        .assert_cookie_present("known_browser");
    assert!(is_signed_in(&app, &this_browser).await);
    assert!(!is_signed_in(&app, &other_browser).await);
    sign_in(&app, None, &user.email, "password").await.assert_status(422);
    sign_in(&app, None, &user.email, NEW_PASSWORD).await.assert_ok();

    open(&app, None, &link)
        .await
        .assert_inertia()
        .component("Auth/ForgotPassword")
        .equals("linkIsDead", true)
        .equals("email", &user.email);
    open(&app, None, "/reset-password/made-up?email=no%00address")
        .await
        .assert_inertia()
        .component("Auth/ForgotPassword")
        .equals("linkIsDead", true)
        .equals("email", "");
    Ok(())
}

#[laravel::test]
async fn a_password_link_takes_an_address_back_from_whoever_signed_up_with_it(app: Application) {
    let mail = mail::fake();
    let form = json!({
        "name": "Somebody Else",
        "email": "mine@books.test",
        "password": "their-password",
        "password_confirmation": "their-password",
    });
    let somebody_else = post(&app, 1, None, "/auth/register", &form).await;
    somebody_else.assert_status(201);

    let link = ask_for_link(&app, &mail, "Mine@Books.test").await;
    let owner = save_password(&app, None, &link, [NEW_PASSWORD; 2]).await;
    open(&app, Some(&owner), "/workspaces/create")
        .await
        .assert_inertia()
        .component("Workspaces/Create")
        .equals("auth.user.email_verified", true);
    assert!(!is_signed_in(&app, &somebody_else).await);
    sign_in(&app, None, "mine@books.test", "their-password")
        .await
        .assert_status(422);
}

#[laravel::test]
async fn the_answer_does_not_show_who_has_an_account(app: Application) -> laravel::Result<()> {
    let mail = mail::fake();
    let user = User::factory().create().await?;
    for email in ["nobody@books.test", user.email.as_str()] {
        assert!(mail.queued::<PasswordLinkMailable>().is_empty());
        let answer = post(&app, 1, None, "/forgot-password", &json!({ "email": email })).await;
        answer.assert_ok();
        assert_eq!(
            answer.json()["message"],
            format!("If {email} has an account, we've sent a link to it.")
        );
    }
    wait_for_links(&mail, 1).await;
    newest_link(&mail, &user.email);
    Ok(())
}

fn with_resend() -> Application {
    app::testing::configure()
        .with_envs([("MAIL_MAILER", "resend"), ("RESEND_API_KEY", "re_test")])
        .create()
}

fn with_saved_jobs() -> Application {
    app::testing::configure()
        .with_env("QUEUE_CONNECTION", "database")
        .create()
}

/// Asks for a link for an unknown and a known address, which get the same answer.
async fn ask_for_both(app: &Application, known: &str) {
    let mut answers = Vec::new();
    for email in ["nobody@books.test", known] {
        let answer = post(app, 1, None, "/forgot-password", &json!({ "email": email })).await;
        answer.assert_ok();
        answers.push(answer.text().replace(email, "ADDRESS"));
    }
    assert_eq!(answers[0], answers[1]);
}

#[laravel::test(app = with_resend)]
async fn the_answer_is_the_same_when_the_mail_fails(app: Application) -> laravel::Result<()> {
    app.freeze_time();
    let user = User::factory().create().await?;
    let outage = client::fake().with("api.resend.com/*", 503);
    ask_for_both(&app, &user.email).await;
    task::timeout(30.seconds(), async {
        while outage.sent().is_empty() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await?;
    drop(outage);

    app.travel(1.minute());
    let mail = mail::fake();
    let link = ask_for_link(&app, &mail, &user.email).await;
    save_password(&app, None, &link, [NEW_PASSWORD; 2])
        .await
        .assert_redirect_to("/workspaces/create");
    Ok(())
}

#[laravel::test(app = with_saved_jobs)]
async fn the_answer_is_the_same_when_the_queue_fails(app: Application) -> laravel::Result<()> {
    app.freeze_time();
    let user = User::factory().create().await?;
    db::query!("ALTER TABLE jobs ADD CONSTRAINT no_new_jobs CHECK (false) NOT VALID")
        .statement()
        .await?;
    ask_for_both(&app, &user.email).await;

    app.travel(1.minute());
    let mail = mail::fake();
    let link = ask_for_link(&app, &mail, &user.email).await;
    save_password(&app, None, &link, [NEW_PASSWORD; 2])
        .await
        .assert_redirect_to("/workspaces/create");
    Ok(())
}

#[laravel::test]
async fn a_new_password_ends_the_wait_and_shuts_out_browsers_that_knew_the_old_one(
    app: Application,
) -> laravel::Result<()> {
    let mail = mail::fake();
    let user = User::factory().create().await?;
    let former = sign_in(&app, None, &user.email, "password").await;
    sign_out(&app, &former).await;
    for browser in [None, Some(&former)] {
        for network in 1..=10 {
            let wrong = json!({ "email": user.email, "password": "wrong" });
            post(&app, network, browser, "/auth/login", &wrong)
                .await
                .assert_status(422);
        }
        sign_in(&app, browser, &user.email, "password").await.assert_status(429);
    }

    let link = ask_for_link(&app, &mail, &user.email).await;
    let owner = save_password(&app, None, &link, [NEW_PASSWORD; 2]).await;
    for browser in [None, Some(&owner)] {
        sign_in(&app, browser, &user.email, NEW_PASSWORD).await.assert_ok();
    }

    let ask = json!({ "email": user.email });
    for network in 1..=10 {
        post(&app, network, Some(&former), "/auth/otp/request", &ask)
            .await
            .assert_ok();
    }
    post(&app, 11, None, "/auth/otp/request", &ask).await.assert_status(429);
    post(&app, 12, Some(&owner), "/auth/otp/request", &ask)
        .await
        .assert_ok();
    Ok(())
}

#[laravel::test]
async fn the_newest_link_works_until_the_next_one_can_be_sent(app: Application) -> laravel::Result<()> {
    let mail = mail::fake();
    app.freeze_time();
    let user = User::factory().create().await?;
    let ask = json!({ "email": user.email });
    // A stranger asks for each link as soon as the limits allow one.
    for round in 1..=40 {
        let mut network = 1;
        let refused = loop {
            let answer = post(&app, network, None, "/forgot-password", &ask).await;
            if answer.status() == 429 {
                break answer;
            }
            network += 1;
        };
        wait_for_links(&mail, round).await;
        app.travel(wait_in_minutes(&refused).minutes());
    }

    let link = newest_link(&mail, &user.email);
    save_password(&app, None, &link, [NEW_PASSWORD; 2])
        .await
        .assert_redirect_to("/workspaces/create");
    Ok(())
}

#[laravel::test]
async fn a_link_signs_out_somebody_else_who_was_signed_in_here(app: Application) -> laravel::Result<()> {
    let mail = mail::fake();
    let people = User::factory().count(2).create().await?;
    let browser = sign_in(&app, None, &people[0].email, "password").await;
    browser.assert_cookie_present("remember_web");

    let link = ask_for_link(&app, &mail, &people[1].email).await;
    let saved = save_password(&app, Some(&browser), &link, [NEW_PASSWORD; 2]).await;
    saved.assert_cookie_expired("remember_web");
    let next = open(&app, Some(&saved), saved.header("location").unwrap()).await;
    assert_eq!(next.json()["clearHistory"], true);
    let me = app.get("/auth/me").with_cookies_from(&saved).await;
    assert_eq!(me.json()["user"]["email"], people[1].email);
    Ok(())
}

#[laravel::test]
async fn an_invited_person_returns_to_the_invitation(app: Application) -> laravel::Result<()> {
    let mail = mail::fake();
    let user = User::factory().create().await?;
    let guest = app.get("/login?redirect=/invitations/from-a-friend").await;
    let link = ask_for_link(&app, &mail, &user.email).await;
    save_password(&app, Some(&guest), &link, [NEW_PASSWORD; 2])
        .await
        .assert_redirect_to("/invitations/from-a-friend");
    Ok(())
}

#[laravel::test]
async fn a_link_never_leads_to_the_host_of_the_request(app: Application) -> laravel::Result<()> {
    let mail = mail::fake();
    let user = User::factory().create().await?;
    app.post("/forgot-password")
        .header("Host", "elsewhere.test")
        .header("X-Forwarded-Host", "elsewhere.test:9")
        .json(json!({ "email": user.email }))
        .await
        .assert_ok();
    wait_for_links(&mail, 1).await;
    newest_link(&mail, &user.email);
    Ok(())
}
