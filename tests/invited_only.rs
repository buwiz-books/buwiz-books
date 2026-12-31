use std::net::TcpListener;
use std::time::Duration;

use app::http::handlers::auth::send_sign_in_code;
use app::mail::{EmailOtpMailable, EmailVerificationMailable, WorkspaceInvitationMailable};
use app::models::{EmailOtpCode, User};
use laravel::cache;
use laravel::config::mail::MailerConfig;
use laravel::db;
use laravel::http::client;
use laravel::mail::{self, Email, MailFake, SentMessage, Transport};
use laravel::task;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;

#[path = "support/external_database.rs"]
mod external_database;

use external_database::finish_once_waited_for;
use external_database::raw_postgres::PgConnection;

const FOUNDER: &str = "founder@books.test";
const JEN: &str = "jen@books.test";

const INVITED_ONLY: [(&str, &str); 2] = [
    ("BOOKS_SIGN_UP", "invited"),
    ("BOOKS_FOUNDERS", "somebody@books.test, Founder@Books.test"),
];

fn invited_only() -> Application {
    app::testing::configure().with_envs(INVITED_ONLY).create()
}

fn invited_only_with_resend() -> Application {
    app::testing::configure()
        .with_envs(INVITED_ONLY)
        .with_envs([("MAIL_MAILER", "resend"), ("RESEND_API_KEY", "re_test")])
        .create()
}

async fn register(app: &Application, path: &str, email: &str) -> TestResponse {
    app.post(path)
        .json(json!({
            "name": "New Person",
            "email": email,
            "password": "password123",
            "password_confirmation": "password123",
        }))
        .await
}

async fn ask_for_code(app: &Application, email: &str) -> TestResponse {
    app.post("/auth/otp/request").json(json!({ "email": email })).await
}

async fn verify_code(app: &Application, email: &str, code: &str) -> TestResponse {
    app.post("/auth/otp/verify")
        .json(json!({ "email": email, "code": code }))
        .await
}

/// Waits for the background work.
async fn wait_until(is_done: impl AsyncFn() -> laravel::Result<bool>) -> laravel::Result<()> {
    task::timeout(30.seconds(), async {
        while !is_done().await? {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        Ok(())
    })
    .await?
}

/// Waits until no code is on its way to the address.
async fn wait_for_the_end_of_the_send(email: &str) -> laravel::Result<()> {
    wait_until(async || {
        let lock = cache::lock(&format!("sign-in-code:{email}"), EmailOtpCode::SEND_LOCK)?;
        Ok(lock.get(async || Ok(())).await?.is_some())
    })
    .await
}

/// Waits until `count` codes were emailed to the address and stored, and the last send has ended.
async fn wait_for_codes(email: &str, count: i64) -> laravel::Result<()> {
    wait_until(async || {
        let stored: Option<i64> = db::query!("SELECT count(*) FROM email_otp_codes WHERE email = {email}")
            .scalar()
            .await?;
        Ok(stored == Some(count))
    })
    .await?;
    wait_for_the_end_of_the_send(email).await
}

fn sent_codes(mail: &MailFake) -> Vec<String> {
    let sent = mail.sent::<EmailOtpMailable>();
    sent.iter().map(|email| email.mailable().code.clone()).collect()
}

async fn create_workspace(app: &Application, person: &User, slug: &str) -> TestResponse {
    app.post("/workspaces")
        .acting_as(person)
        .json(json!({ "name": slug, "slug": slug }))
        .await
}

async fn invite(app: &Application, founder: &User, email: &str) {
    app.post("/w/carinderia/invitations")
        .acting_as(founder)
        .json(json!({ "email": email, "role": "owner" }))
        .await
        .assert_status(201);
}

async fn founder_with_workspace(app: &Application) -> laravel::Result<User> {
    let founder = User::factory().state(|user, _| user.email(FOUNDER)).create().await?;
    create_workspace(app, &founder, "carinderia").await.assert_status(201);
    Ok(founder)
}

#[laravel::test(app = invited_only)]
async fn a_stranger_gets_no_account(app: Application) -> laravel::Result<()> {
    let mail = mail::fake();
    for path in ["/register", "/auth/register"] {
        register(&app, path, "stranger@books.test")
            .await
            .assert_status(422)
            .assert_invalid(&["email"]);
    }
    for paths in [
        ["/login/otp", "/login/otp/verify"],
        ["/auth/otp/request", "/auth/otp/verify"],
    ] {
        let ask = json!({ "email": "stranger@books.test" });
        app.post(paths[0]).json(ask).await.assert_ok();
        send_sign_in_code("stranger@books.test", EmailOtpCode::MAIL_LIMIT).await?;
        mail.assert_not_sent::<EmailOtpMailable>();

        // The invitation of someone with a code can end before they use it.
        let mut code = String::new();
        EmailOtpCode::send("stranger@books.test", |sent| {
            code.clone_from(&sent);
            EmailVerificationMailable {
                code: sent,
                expires_in_minutes: EmailOtpCode::LIFETIME_MINUTES,
            }
        })
        .await?;
        let refused = app
            .post(paths[1])
            .json(json!({ "email": "stranger@books.test", "code": code }))
            .await;
        refused.assert_status(422).assert_invalid(&["code"]);
        assert_eq!(
            refused.json()["errors"]["code"][0],
            "Only invited people can create an account. Ask the owner of your business for an invitation."
        );
    }
    app.assert_database_count("users", 0).await;
    Ok(())
}

#[laravel::test(app = invited_only)]
async fn a_refused_sign_up_says_the_same_to_everybody(app: Application) -> laravel::Result<()> {
    User::factory().state(|user, _| user.email(JEN)).create().await?;
    for path in ["/register", "/auth/register"] {
        let known = register(&app, path, JEN).await;
        let unknown = register(&app, path, "stranger@books.test").await;
        known.assert_status(422).assert_invalid(&["email"]).assert_see(
            "Only invited people can create an account. Ask the owner of your business for an invitation. \
             If you already have an account, sign in instead.",
        );
        unknown.assert_status(422);
        assert_eq!(known.json(), unknown.json());

        let short_password = |email: &str| {
            app.post(path).json(json!({
                "name": "New Person",
                "email": email,
                "password": "short",
                "password_confirmation": "short",
            }))
        };
        let known = short_password(JEN).await;
        let unknown = short_password("stranger@books.test").await;
        known.assert_status(422).assert_invalid(&["password"]);
        unknown.assert_status(422);
        assert_eq!(known.json(), unknown.json());
    }
    app.assert_database_count("users", 1).await;
    Ok(())
}

#[laravel::test(app = invited_only)]
async fn an_address_with_an_account_gets_the_same_refusal(app: Application) -> laravel::Result<()> {
    let _mail = mail::fake();
    let founder = founder_with_workspace(&app).await?;
    invite(&app, &founder, JEN).await;
    User::factory().state(|user, _| user.email(JEN)).create().await?;
    for path in ["/register", "/auth/register"] {
        let stranger = register(&app, path, "stranger@books.test").await;
        stranger.assert_status(422).assert_invalid(&["email"]);
        for email in [FOUNDER, JEN] {
            let known = register(&app, path, email).await;
            known.assert_status(422);
            assert_eq!(known.json(), stranger.json());
        }
    }
    app.assert_database_count("users", 2).await;
    Ok(())
}

/// Signs up a founder while a colleague saves an account with the address, and then a stranger.
async fn sign_up_at_the_same_moment(app: &Application, url: &str) -> laravel::Result<[TestResponse; 2]> {
    let mut colleague = PgConnection::connect(url).await?;
    colleague
        .batch(&format!(
            "BEGIN;
             INSERT INTO users (name, email, password, created_at, updated_at)
             VALUES ('First Person', '{FOUNDER}', 'hash', now(), now())"
        ))
        .await?;
    let (founder, saved) = tokio::join!(
        register(app, "/auth/register", FOUNDER),
        finish_once_waited_for(&mut colleague, 1, "SELECT 1"),
    );
    saved?;
    Ok([founder, register(app, "/auth/register", "stranger@books.test").await])
}

#[laravel::test]
async fn an_address_taken_at_the_same_moment_gets_the_same_refusal(_app: Application) -> laravel::Result<()> {
    let (external_app, database) = external_database::migrated_app_with("same_refusal", &INVITED_ONLY).await?;
    let url = external_database::database_url(&database)?;
    let app = external_app.clone();
    let answers = external_app
        .scope(async move || sign_up_at_the_same_moment(&app, &url).await)
        .await;
    external_database::drop_database(database).await?;

    let [founder, stranger] = answers?;
    founder.assert_status(422);
    stranger.assert_status(422);
    assert_eq!(founder.json(), stranger.json());
    Ok(())
}

#[laravel::test(app = invited_only)]
async fn a_code_sign_in_can_be_remembered_and_opens_the_last_business(app: Application) -> laravel::Result<()> {
    let mail = mail::fake();
    let founder = founder_with_workspace(&app).await?;
    create_workspace(&app, &founder, "bakery").await.assert_status(201);
    app.get("/w/bakery")
        .acting_as(&founder)
        .header("X-Inertia", "true")
        .await
        .assert_ok();
    for (count, remember) in [(1, true), (2, false)] {
        ask_for_code(&app, FOUNDER).await.assert_ok();
        wait_for_codes(FOUNDER, count).await?;
        let code = sent_codes(&mail).pop();
        let signed_in = app
            .post("/auth/otp/verify")
            .json(json!({ "email": FOUNDER, "code": code, "remember": remember }))
            .await;
        signed_in.assert_ok();
        if remember {
            signed_in.assert_cookie_present("remember_web");
        } else {
            signed_in.assert_cookie_missing("remember_web");
        }
        app.get("/home")
            .with_cookies_from(&signed_in)
            .await
            .assert_redirect_to("/w/bakery");
    }
    Ok(())
}

#[laravel::test(app = invited_only)]
async fn asking_for_a_code_says_the_same_to_everybody(app: Application) -> laravel::Result<()> {
    let mail = mail::fake();
    User::factory().state(|user, _| user.email(JEN)).create().await?;
    let stranger = ask_for_code(&app, "stranger@books.test").await;
    let member = ask_for_code(&app, JEN).await;
    stranger.assert_ok();
    member.assert_ok();
    assert_eq!(stranger.json(), member.json());

    wait_for_codes(JEN, 1).await?;
    send_sign_in_code("stranger@books.test", EmailOtpCode::MAIL_LIMIT).await?;
    mail.assert_sent_times::<EmailOtpMailable>(1);
    mail.assert_sent_to::<EmailOtpMailable>(JEN);
    Ok(())
}

#[laravel::test(app = invited_only)]
async fn the_page_for_the_code_says_the_same_to_everybody(app: Application) -> laravel::Result<()> {
    let _mail = mail::fake();
    User::factory().state(|user, _| user.email(JEN)).create().await?;
    let mut statuses = Vec::new();
    for email in ["stranger@books.test", JEN] {
        let asked = app
            .post("/login/otp")
            .header("X-Inertia", "true")
            .header("X-Requested-With", "XMLHttpRequest")
            .json(json!({ "email": email }))
            .await;
        asked.assert_redirect_to("/login/otp");
        statuses.push(asked.status());
        app.get("/login/otp")
            .with_cookies_from(&asked)
            .header("X-Inertia", "true")
            .await
            .assert_inertia()
            .component("Auth/Login")
            .equals("otpSent", true)
            .equals("otpEmail", email)
            .equals(
                "status",
                format!("If {email} can sign in here, we've sent a 6-digit code to it."),
            );
    }
    assert_eq!(statuses[0], statuses[1]);
    Ok(())
}

/// Stops the application the way a server does that can't take its address.
async fn stop(app: &Application) {
    let taken = TcpListener::bind("127.0.0.1:0").unwrap();
    let served = app.clone().serve(taken.local_addr().unwrap()).await;
    assert!(served.is_err());
}

#[laravel::test(app = invited_only)]
async fn a_stopping_server_asks_everybody_to_try_again(app: Application) {
    let mail = mail::fake();
    stop(&app).await;
    let says = "Books is restarting. Try again in a moment.";
    let mut answers = Vec::new();
    for email in ["stranger@books.test", FOUNDER] {
        let answer = ask_for_code(&app, email).await;
        answer.assert_status(503);
        assert_eq!(answer.json()["message"], says);
        answers.push(answer.text());

        app.post("/login/otp")
            .header("X-Inertia", "true")
            .header("X-Requested-With", "XMLHttpRequest")
            .from("/login")
            .json(json!({ "email": email }))
            .header("Accept", "text/html, application/xhtml+xml")
            .await
            .assert_redirect_to("/login")
            .assert_invalid_messages(&[("email", says)]);
    }
    assert_eq!(answers[0], answers[1]);
    mail.assert_nothing_sent();
}

#[laravel::test(app = invited_only)]
async fn asking_for_codes_has_the_same_limit_for_everybody(app: Application) -> laravel::Result<()> {
    let _mail = mail::fake();
    app.freeze_time();
    User::factory().state(|user, _| user.email(JEN)).create().await?;
    for email in ["stranger@books.test", JEN] {
        let ask = |network: u8| {
            app.post("/auth/otp/request")
                .with_ip([203, 0, 113, network])
                .json(json!({ "email": email }))
        };
        for network in 1..=10 {
            ask(network).await.assert_ok();
        }
        ask(11).await.assert_status(429);
    }
    Ok(())
}

/// Asks for a second code while the first one waits to be stored, and returns the emailed codes and the answer to the
/// first of them.
async fn ask_during_a_send(app: &Application, url: &str) -> laravel::Result<(Vec<String>, TestResponse)> {
    let mail = mail::fake();
    let mut colleague = PgConnection::connect(url).await?;
    colleague
        .batch("BEGIN; LOCK TABLE email_otp_codes IN SHARE ROW EXCLUSIVE MODE")
        .await?;
    ask_for_code(app, FOUNDER).await.assert_ok();
    wait_until(async || Ok(sent_codes(&mail).len() == 1)).await?;

    ask_for_code(app, FOUNDER).await.assert_ok();
    // The same work as the request's own, awaited here to know that it has ended.
    task::timeout(30.seconds(), send_sign_in_code(FOUNDER, EmailOtpCode::MAIL_LIMIT)).await??;
    finish_once_waited_for(&mut colleague, 1, "SELECT 1").await?;
    wait_for_codes(FOUNDER, 1).await?;
    let codes = sent_codes(&mail);
    let answer = verify_code(app, FOUNDER, &codes[0]).await;
    Ok((codes, answer))
}

#[laravel::test]
async fn a_request_during_a_send_gets_the_code_on_its_way(_app: Application) -> laravel::Result<()> {
    let (external_app, database) = external_database::migrated_app_with("code_on_its_way", &INVITED_ONLY).await?;
    let url = external_database::database_url(&database)?;
    let app = external_app.clone();
    let outcome = external_app
        .scope(async move || ask_during_a_send(&app, &url).await)
        .await;
    external_database::drop_database(database).await?;

    let (codes, answer) = outcome?;
    assert_eq!(codes.len(), 1);
    answer.assert_ok();
    Ok(())
}

/// Never finishes a mail.
struct HeldMail;

impl Transport for HeldMail {
    async fn send(&self, _email: &Email) -> laravel::Result<SentMessage> {
        std::future::pending().await
    }
}

fn invited_only_with_held_mail() -> Application {
    app::testing::configure()
        .with_envs(INVITED_ONLY)
        .with_env("MAIL_MAILER", "held")
        .with_config(|config, _| {
            config.mail.add_mailer("held", MailerConfig::custom("held"));
        })
        .with_services(|app| {
            app.mail().extend("held", async |_, _| Ok(HeldMail));
        })
        .create()
}

#[laravel::test(app = invited_only_with_held_mail)]
async fn a_mail_past_its_limit_fails_and_stores_no_code(app: Application) -> laravel::Result<()> {
    app.freeze_time();
    let mail = mail::fake();
    send_sign_in_code(FOUNDER, EmailOtpCode::MAIL_LIMIT).await?;
    let last = sent_codes(&mail).remove(0);
    drop(mail);

    let error = send_sign_in_code(FOUNDER, Duration::from_millis(100))
        .await
        .expect_err("a mail past its limit");
    assert!(error.is::<task::TimedOut>());
    let mut late = String::new();
    let sent = EmailOtpCode::send_within(Duration::from_millis(100), FOUNDER, |code| {
        late.clone_from(&code);
        EmailOtpMailable {
            code,
            expires_in_minutes: EmailOtpCode::LIFETIME_MINUTES,
        }
    });
    assert!(sent.await.is_err());
    app.assert_database_count("email_otp_codes", 1).await;
    let refused = verify_code(&app, FOUNDER, &late).await;
    refused.assert_status(422);
    assert_eq!(refused.json()["errors"]["code"][0], EmailOtpCode::REFUSED);
    verify_code(&app, FOUNDER, &last).await.assert_ok();

    let mail = mail::fake();
    ask_for_code(&app, FOUNDER).await.assert_ok();
    wait_for_codes(FOUNDER, 2).await?;
    verify_code(&app, FOUNDER, &sent_codes(&mail)[0]).await.assert_ok();
    Ok(())
}

/// Stores a code only after the time limit of its mail has passed, and returns the answer to that code.
async fn store_slowly(app: &Application, url: &str) -> laravel::Result<TestResponse> {
    let mail = mail::fake();
    let mut colleague = PgConnection::connect(url).await?;
    colleague
        .batch("BEGIN; LOCK TABLE email_otp_codes IN SHARE ROW EXCLUSIVE MODE")
        .await?;
    let mail_limit = Duration::from_millis(100);
    let finish_late = async {
        wait_until(async || Ok(sent_codes(&mail).len() == 1)).await?;
        tokio::time::sleep(mail_limit * 3).await;
        finish_once_waited_for(&mut colleague, 1, "SELECT 1").await
    };
    let (sent, finished) = tokio::join!(send_sign_in_code(FOUNDER, mail_limit), finish_late);
    finished?;
    sent?;
    Ok(verify_code(app, FOUNDER, &sent_codes(&mail)[0]).await)
}

#[laravel::test]
async fn a_slow_store_after_the_mail_still_stores_the_code(_app: Application) -> laravel::Result<()> {
    let (external_app, database) = external_database::migrated_app_with("slow_store", &INVITED_ONLY).await?;
    let url = external_database::database_url(&database)?;
    let app = external_app.clone();
    let answer = external_app.scope(async move || store_slowly(&app, &url).await).await;
    external_database::drop_database(database).await?;

    answer?.assert_ok();
    Ok(())
}

/// Lets the lock of a waiting send run out and takes it, and returns whether it is still held after that send.
async fn take_the_lock_during_a_send(app: &Application, url: &str) -> laravel::Result<bool> {
    let mail = mail::fake();
    let mut colleague = PgConnection::connect(url).await?;
    colleague
        .batch("BEGIN; LOCK TABLE email_otp_codes IN SHARE ROW EXCLUSIVE MODE")
        .await?;
    let other = cache::lock(&format!("sign-in-code:{FOUNDER}"), EmailOtpCode::SEND_LOCK)?;
    let take_over = async {
        wait_until(async || Ok(sent_codes(&mail).len() == 1)).await?;
        app.travel(16.seconds());
        assert!(other.acquire().await?);
        finish_once_waited_for(&mut colleague, 1, "SELECT 1").await
    };
    let (sent, taken) = tokio::join!(send_sign_in_code(FOUNDER, EmailOtpCode::MAIL_LIMIT), take_over);
    sent?;
    taken?;
    other.release().await
}

#[laravel::test]
async fn a_send_releases_only_its_own_lock(_app: Application) -> laravel::Result<()> {
    let (external_app, database) = external_database::migrated_app_with("send_lock", &INVITED_ONLY).await?;
    let url = external_database::database_url(&database)?;
    let app = external_app.clone();
    let outcome = external_app
        .scope(async move || take_the_lock_during_a_send(&app, &url).await)
        .await;
    external_database::drop_database(database).await?;

    assert!(outcome?, "the other lock is still held");
    Ok(())
}

#[laravel::test(app = invited_only)]
async fn a_request_after_a_send_gets_a_new_code_at_once(app: Application) -> laravel::Result<()> {
    let mail = mail::fake();
    app.freeze_time();
    User::factory().state(|user, _| user.email(JEN)).create().await?;
    for count in 1..=2 {
        ask_for_code(&app, JEN).await.assert_ok();
        wait_for_codes(JEN, count).await?;
    }
    let codes = sent_codes(&mail);
    assert_eq!(codes.len(), 2);
    verify_code(&app, JEN, &codes[1]).await.assert_ok();
    Ok(())
}

#[laravel::test(app = invited_only)]
async fn a_new_code_works_at_once_after_five_wrong_tries(app: Application) -> laravel::Result<()> {
    let mail = mail::fake();
    app.freeze_time();
    User::factory().state(|user, _| user.email(JEN)).create().await?;
    ask_for_code(&app, JEN).await.assert_ok();
    wait_for_codes(JEN, 1).await?;
    for _ in 0..5 {
        assert!(!EmailOtpCode::redeem(JEN, "wrong").await?);
    }
    verify_code(&app, JEN, &sent_codes(&mail)[0]).await.assert_status(422);

    ask_for_code(&app, JEN).await.assert_ok();
    wait_for_codes(JEN, 2).await?;
    verify_code(&app, JEN, &sent_codes(&mail)[1]).await.assert_ok();
    Ok(())
}

#[laravel::test(app = invited_only)]
async fn an_invalid_address_is_an_error_on_the_field(app: Application) {
    for path in ["/register", "/auth/register"] {
        for email in ["a\u{0}b@x.com", "no address"] {
            register(&app, path, email)
                .await
                .assert_status(422)
                .assert_invalid(&["email"]);
        }
    }
}

#[laravel::test(app = invited_only_with_resend)]
async fn a_failed_email_leaves_the_last_code_working_and_a_new_one_can_be_asked_for(
    app: Application,
) -> laravel::Result<()> {
    app.freeze_time();
    User::factory().state(|user, _| user.email(JEN)).create().await?;
    let mail = mail::fake();
    ask_for_code(&app, JEN).await.assert_ok();
    wait_for_codes(JEN, 1).await?;
    drop(mail);

    let outage = client::fake().with("api.resend.com/*", 503);
    assert!(send_sign_in_code(JEN, EmailOtpCode::MAIL_LIMIT).await.is_err());
    outage.assert_sent_count(1);
    let stranger = ask_for_code(&app, "stranger@books.test").await;
    let member = ask_for_code(&app, JEN).await;
    stranger.assert_ok();
    member.assert_ok();
    assert_eq!(stranger.json(), member.json());
    wait_until(async || Ok(outage.sent().len() == 2)).await?;
    wait_for_the_end_of_the_send(JEN).await?;
    assert!(EmailOtpCode::is_usable(JEN).await?, "the last code still works");
    drop(outage);

    let mail = mail::fake();
    ask_for_code(&app, JEN).await.assert_ok();
    wait_for_codes(JEN, 2).await?;
    verify_code(&app, JEN, &sent_codes(&mail)[0]).await.assert_ok();
    Ok(())
}

#[laravel::test(app = invited_only)]
async fn an_invited_person_opens_an_account_and_joins(app: Application) -> laravel::Result<()> {
    let mail = mail::fake();
    let founder = founder_with_workspace(&app).await?;
    invite(&app, &founder, "Jen@Books.test").await;

    let session = register(&app, "/auth/register", JEN).await;
    session.assert_status(201);
    let codes = mail.sent::<EmailVerificationMailable>();
    let code = &codes.last().expect("an email with a code").mailable().code;
    app.post("/verify-email")
        .with_cookies_from(&session)
        .json(json!({ "code": code }))
        .await
        .assert_ok();
    let invitations = mail.sent::<WorkspaceInvitationMailable>();
    let token = &invitations.last().expect("an invitation").mailable().token;
    app.post(format!("/invitations/{token}/accept"))
        .with_cookies_from(&session)
        .await
        .assert_ok();

    app.assert_database_count("users", 2).await;
    app.assert_database_count("workspace_members", 2).await;
    Ok(())
}

#[laravel::test(app = invited_only)]
async fn an_invited_person_opens_an_account_with_a_code(app: Application) -> laravel::Result<()> {
    let mail = mail::fake();
    let founder = founder_with_workspace(&app).await?;
    invite(&app, &founder, JEN).await;
    ask_for_code(&app, JEN).await.assert_ok();
    wait_for_codes(JEN, 1).await?;
    verify_code(&app, JEN, &sent_codes(&mail)[0]).await.assert_ok();
    app.assert_database_count("users", 2).await;
    Ok(())
}

#[laravel::test(app = invited_only)]
async fn an_old_or_taken_back_invitation_opens_nothing(app: Application) -> laravel::Result<()> {
    let _mail = mail::fake();
    let founder = founder_with_workspace(&app).await?;
    invite(&app, &founder, JEN).await;
    invite(&app, &founder, "ben@books.test").await;
    db::query!("UPDATE workspace_invitations SET expires_at = now() - INTERVAL '1 second' WHERE email = {JEN}")
        .update()
        .await?;
    db::query!("UPDATE workspace_invitations SET revoked_at = now() WHERE email = 'ben@books.test'")
        .update()
        .await?;

    for email in [JEN, "ben@books.test"] {
        register(&app, "/auth/register", email).await.assert_status(422);
    }
    app.assert_database_count("users", 1).await;
    Ok(())
}

#[laravel::test(app = invited_only)]
async fn only_a_founder_opens_a_business(app: Application) -> laravel::Result<()> {
    let founder = User::factory().state(|user, _| user.email(FOUNDER)).create().await?;
    let jen = User::factory().state(|user, _| user.email(JEN)).create().await?;
    for slug in ["one", "two", "three"] {
        create_workspace(&app, &founder, slug).await.assert_status(201);
    }
    create_workspace(&app, &jen, "four").await.assert_status(403);
    app.assert_database_count("workspaces", 3).await;

    for (person, may_create) in [(&founder, true), (&jen, false)] {
        app.get("/workspaces/create")
            .acting_as(person)
            .await
            .assert_inertia()
            .equals("can_create_workspace", may_create)
            .equals("sign_up_open", false);
    }
    Ok(())
}

#[laravel::test(app = invited_only)]
async fn a_founder_opens_the_first_account(app: Application) {
    let _mail = mail::fake();
    register(&app, "/auth/register", FOUNDER).await.assert_status(201);
}
