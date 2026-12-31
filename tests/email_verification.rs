use app::mail::{EmailOtpMailable, EmailVerificationMailable, WorkspaceInvitationMailable};
use app::models::{EmailOtpCode, User};
use laravel::db;
use laravel::http::client;
use laravel::mail::{self, MailFake};
use laravel::model::update;
use laravel::task;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

#[path = "support/external_database.rs"]
mod external_database;

use external_database::finish_once_waited_for;
use external_database::raw_postgres::PgConnection;

const PASSWORD: &str = "password123";

async fn open_page(app: &Application, session: &TestResponse, page: &str) -> TestResponse {
    app.get(page)
        .with_cookies_from(session)
        .header("X-Inertia", "true")
        .header("X-Requested-With", "XMLHttpRequest")
        .await
}

/// Sends a form the way the Inertia router does, from `page`.
async fn submit(app: &Application, session: &TestResponse, page: &str, to: &str, body: Value) -> TestResponse {
    app.post(to)
        .with_cookies_from(session)
        .header("X-Inertia", "true")
        .header("X-Requested-With", "XMLHttpRequest")
        .from(page)
        .json(body)
        .header("Accept", "text/html, application/xhtml+xml")
        .await
}

/// Signs up from `page`, a sign-up page that may name where to go afterwards, and returns the new session.
async fn sign_up(app: &Application, page: &str, email: &str) -> TestResponse {
    let guest = app.get(page).await;
    let form = json!({
        "name": "New Person",
        "email": email,
        "password": PASSWORD,
        "password_confirmation": PASSWORD,
    });
    let session = submit(app, &guest, page, "/register", form).await;
    session.assert_redirect_to("/verify-email");
    session
}

async fn confirm(app: &Application, session: &TestResponse, code: &str) -> TestResponse {
    submit(app, session, "/verify-email", "/verify-email", json!({ "code": code })).await
}

fn last_code(mail: &MailFake, email: &str) -> String {
    let sent = mail.sent::<EmailVerificationMailable>();
    let last = sent.last().expect("an email with a code");
    assert!(last.has_to(email));
    last.mailable().code.clone()
}

#[laravel::test]
async fn a_new_person_confirms_their_email_before_creating_a_workspace(app: Application) {
    let mail = mail::fake();
    let session = sign_up(&app, "/register", "new@books.test").await;
    open_page(&app, &session, "/verify-email")
        .await
        .assert_inertia()
        .component("Auth/VerifyEmail")
        .equals("email", "new@books.test")
        .equals("codeSent", true)
        .equals("auth.user.email_verified", false);

    let workspace = json!({ "name": "New Co", "slug": "new-co" });
    open_page(&app, &session, "/workspaces/create")
        .await
        .assert_redirect_to("/verify-email");
    app.post("/workspaces")
        .with_cookies_from(&session)
        .json(&workspace)
        .await
        .assert_status(403);

    let code = last_code(&mail, "new@books.test");
    confirm(&app, &session, &code).await.assert_redirect_to("/home");
    app.post("/workspaces")
        .with_cookies_from(&session)
        .json(&workspace)
        .await
        .assert_status(201);

    // Unlike a first sign-in by code, confirming keeps the password.
    app.post("/auth/login")
        .json(json!({ "email": "new@books.test", "password": PASSWORD }))
        .await
        .assert_ok();
    open_page(&app, &session, "/verify-email")
        .await
        .assert_redirect_to("/home");
}

#[laravel::test]
async fn an_invited_person_confirms_their_email_before_joining(app: Application) -> laravel::Result<()> {
    let mail = mail::fake();
    let owner = User::factory().create().await?;
    app.post("/workspaces")
        .acting_as(&owner)
        .json(json!({ "name": "Team Co", "slug": "team-co" }))
        .await
        .assert_status(201);
    app.post("/w/team-co/invitations")
        .acting_as(&owner)
        .json(json!({ "email": "invited@books.test", "role": "viewer" }))
        .await
        .assert_status(201);
    let token = mail.sent::<WorkspaceInvitationMailable>()[0].mailable().token.clone();
    let invitation = format!("/invitations/{token}");
    let accept = format!("{invitation}/accept");

    let session = sign_up(&app, &format!("/register?redirect={invitation}"), "invited@books.test").await;
    app.post(&accept).with_cookies_from(&session).await.assert_status(403);
    submit(&app, &session, &invitation, &accept, json!({}))
        .await
        .assert_redirect_to("/verify-email");
    open_page(&app, &session, "/home")
        .await
        .assert_redirect_to("/workspaces/create");
    open_page(&app, &session, "/workspaces/create")
        .await
        .assert_redirect_to("/verify-email");

    let code = last_code(&mail, "invited@books.test");
    confirm(&app, &session, &code).await.assert_redirect_to(&invitation);
    app.post(&accept).with_cookies_from(&session).await.assert_ok();
    Ok(())
}

#[laravel::test]
async fn an_unconfirmed_member_keeps_working_but_cannot_invite(app: Application) -> laravel::Result<()> {
    let mail = mail::fake();
    let mut owner = User::factory().create().await?;
    app.post("/workspaces")
        .acting_as(&owner)
        .json(json!({ "name": "Older Co", "slug": "older-co" }))
        .await
        .assert_status(201);
    update!(owner {
        email_verified_at: None
    })
    .await?;
    let session = app
        .post("/auth/login")
        .json(json!({ "email": owner.email, "password": "password" }))
        .await;

    app.get("/w/older-co").with_cookies_from(&session).await.assert_ok();
    let (invite, invitation) = (
        "/w/older-co/invitations",
        json!({ "email": "friend@books.test", "role": "viewer" }),
    );
    app.post(invite)
        .with_cookies_from(&session)
        .json(&invitation)
        .await
        .assert_status(403);
    submit(&app, &session, "/w/older-co/settings", invite, invitation)
        .await
        .assert_redirect_to("/verify-email");
    mail.assert_nothing_sent();

    let members = "/w/older-co/settings?tab=members";
    open_page(
        &app,
        &session,
        "/verify-email?redirect=%2Fw%2Folder-co%2Fsettings%3Ftab%3Dmembers",
    )
    .await
    .assert_inertia()
    .equals("codeSent", false);
    submit(&app, &session, "/verify-email", "/verify-email/code", json!({}))
        .await
        .assert_redirect_to("/verify-email");
    let code = last_code(&mail, &owner.email);
    confirm(&app, &session, &code).await.assert_redirect_to(members);

    let resent = app.post("/verify-email/code").with_cookies_from(&session).await;
    resent.assert_ok();
    assert_eq!(resent.json()["sent"], false);
    mail.assert_sent_times::<EmailVerificationMailable>(1);
    Ok(())
}

#[laravel::test]
async fn a_code_stops_working_after_five_wrong_tries(app: Application) {
    let mail = mail::fake();
    let session = sign_up(&app, "/register", "typo@books.test").await;
    let code = last_code(&mail, "typo@books.test");
    let wrong = if code == "000000" { "111111" } else { "000000" };

    for tried in [wrong, wrong, wrong, wrong, wrong, &code] {
        confirm(&app, &session, tried)
            .await
            .assert_redirect_to("/verify-email")
            .assert_invalid(&["code"]);
    }
    open_page(&app, &session, "/verify-email")
        .await
        .assert_inertia()
        .equals("codeSent", false);

    submit(&app, &session, "/verify-email", "/verify-email/code", json!({})).await;
    let code = last_code(&mail, "typo@books.test");
    confirm(&app, &session, &code).await.assert_redirect_to("/home");
}

/// Asks for a sign-in code from one of many networks.
async fn ask_for_code(app: &Application, network: u8, email: &str) -> TestResponse {
    app.post("/auth/otp/request")
        .with_ip([203, 0, 113, network])
        .json(json!({ "email": email }))
        .await
}

fn wait_in_minutes(refused: &TestResponse) -> u32 {
    refused.assert_status(429);
    let seconds: Option<u32> = refused.header("retry-after").and_then(|seconds| seconds.parse().ok());
    seconds.expect("a time to wait").div_ceil(60)
}

#[laravel::test]
async fn codes_are_limited_by_address_whoever_asks(app: Application) {
    let _mail = mail::fake();
    app.freeze_time();
    let email = "wanted@books.test";
    let session = sign_up(&app, "/register", email).await;
    for network in 1..=9 {
        ask_for_code(&app, network, email).await.assert_ok();
    }
    let refused = ask_for_code(&app, 10, "Wanted@Books.test").await;
    assert_eq!(wait_in_minutes(&refused), 6, "ten codes, then one every 6 minutes");
    ask_for_code(&app, 10, "someone-else@books.test").await.assert_ok();

    // Nobody else can use up the codes of a browser that is signed in, not even before the email is confirmed.
    let resend = || app.post("/verify-email/code").with_cookies_from(&session);
    for _ in 1..=10 {
        resend().await.assert_ok();
    }
    assert_eq!(wait_in_minutes(&resend().await), 6);

    for _ in 0..2 {
        app.travel(1.hours());
        for network in 1..=10 {
            ask_for_code(&app, network, email).await.assert_ok();
        }
    }
    app.travel(1.hours());
    for network in 1..=3 {
        ask_for_code(&app, network, email).await.assert_ok();
    }
    for network in 4..=15 {
        let refused = ask_for_code(&app, network, email).await;
        assert_eq!(wait_in_minutes(&refused), 12, "thirty codes, then one every 48 minutes");
    }
}

#[laravel::test]
async fn a_wrong_sign_in_code_returns_to_the_form(app: Application) {
    let mail = mail::fake();
    let guest = app.get("/login").await;
    open_page(&app, &guest, "/login/otp").await.assert_redirect_to("/login");

    submit(
        &app,
        &guest,
        "/login",
        "/login/otp",
        json!({ "email": "Reader@Books.test" }),
    )
    .await
    .assert_redirect_to("/login/otp");
    let code = mail.sent::<EmailOtpMailable>()[0].mailable().code.clone();
    let wrong = if code == "000000" { "111111" } else { "000000" };
    let try_code = |code: &str| {
        let body = json!({ "email": "reader@books.test", "code": code });
        submit(&app, &guest, "/login/otp", "/login/otp/verify", body)
    };
    try_code(wrong)
        .await
        .assert_redirect_to("/login/otp")
        .assert_invalid(&["code"]);
    open_page(&app, &guest, "/login/otp")
        .await
        .assert_inertia()
        .component("Auth/Login")
        .equals("otpSent", true)
        .equals("otpEmail", "reader@books.test");
    open_page(&app, &guest, "/login")
        .await
        .assert_inertia()
        .equals("otpSent", false);

    let new_session = app.get("/login").await;
    let body = json!({ "email": "reader@books.test", "code": wrong });
    let refused = submit(&app, &new_session, "/login/otp", "/login/otp/verify", body).await;
    open_page(&app, &refused, "/login/otp")
        .await
        .assert_inertia()
        .equals("otpEmail", "reader@books.test");

    try_code(&code).await.assert_redirect_to("/workspaces/create");
}

#[laravel::test]
async fn an_error_from_an_ended_code_page_reaches_the_sign_in_page(app: Application) {
    let guest = app.get("/login").await;
    let body = json!({ "email": "nobody@books.test", "password": PASSWORD });
    let refused = submit(&app, &guest, "/login/otp", "/login", body).await;
    refused.assert_redirect_to("/login/otp");

    let moved = open_page(&app, &guest, "/login/otp").await;
    moved.assert_redirect_to("/login").assert_invalid(&["email"]);
}

#[laravel::test]
async fn a_code_works_for_ten_minutes(app: Application) -> laravel::Result<()> {
    let mail = mail::fake();
    let session = sign_up(&app, "/register", "late@books.test").await;
    for (minutes, works) in [(9, true), (1, false)] {
        db::query!("UPDATE email_otp_codes SET expires_at = expires_at - make_interval(mins => {minutes})")
            .update()
            .await?;
        open_page(&app, &session, "/verify-email")
            .await
            .assert_inertia()
            .equals("codeSent", works);
    }
    let code = last_code(&mail, "late@books.test");
    confirm(&app, &session, &code).await.assert_invalid(&["code"]);
    Ok(())
}

#[laravel::test]
async fn codes_are_deleted_a_day_after_they_end(_app: Application) -> laravel::Result<()> {
    let _mail = mail::fake();
    send_code("gone@books.test").await?;
    db::query!("UPDATE email_otp_codes SET expires_at = now() - INTERVAL '2 days'")
        .update()
        .await?;
    let code = send_code("here@books.test").await?;

    EmailOtpCode::purge_expired().await?;

    let left: Vec<String> = db::query!("SELECT email FROM email_otp_codes").select_as().await?;
    assert_eq!(left, ["here@books.test"]);
    assert!(EmailOtpCode::redeem("here@books.test", &code).await?);
    Ok(())
}

fn app_with_resend() -> Application {
    app::testing::configure()
        .with_envs([("MAIL_MAILER", "resend"), ("RESEND_API_KEY", "re_test")])
        .create()
}

#[laravel::test(app = app_with_resend)]
async fn a_failed_email_does_not_undo_the_sign_up(app: Application) {
    let _outage = client::fake().with("api.resend.com/*", 503);
    let session = sign_up(&app, "/register", "outage@books.test").await;

    open_page(&app, &session, "/verify-email")
        .await
        .assert_inertia()
        .component("Auth/VerifyEmail")
        .equals("codeSent", false);
}

async fn send_code(email: &str) -> laravel::Result<String> {
    let mut sent = String::new();
    EmailOtpCode::send(email, |code| {
        sent.clone_from(&code);
        EmailVerificationMailable {
            code,
            expires_in_minutes: EmailOtpCode::LIFETIME_MINUTES,
        }
    })
    .await?;
    Ok(sent)
}

#[laravel::test(app = app_with_resend)]
async fn a_new_code_replaces_the_last_one_once_its_email_is_sent(_app: Application) -> laravel::Result<()> {
    let email = "again@books.test";
    let mail = mail::fake();
    let first = send_code(email).await?;
    drop(mail);

    let outage = client::fake().with("api.resend.com/*", 503);
    assert!(send_code(email).await.is_err());
    assert!(EmailOtpCode::is_usable(email).await?, "the first code still works");
    drop(outage);

    let _mail = mail::fake();
    let second = send_code(email).await?;
    assert!(!EmailOtpCode::redeem(email, &first).await?);
    assert!(EmailOtpCode::redeem(email, &second).await?);
    Ok(())
}

#[laravel::test]
async fn a_code_that_was_sent_works_even_if_the_request_was_cut_off(_app: Application) -> laravel::Result<()> {
    let (mail, email) = (mail::fake(), "gone@books.test");
    let cut_off = task::timeout(0.seconds(), send_code(email)).await;
    assert!(cut_off.is_err(), "the request ended before the code was stored");

    for _ in 0..100 {
        if EmailOtpCode::is_usable(email).await? {
            break;
        }
        task::sleep(20.milliseconds()).await;
    }
    assert!(EmailOtpCode::redeem(email, &last_code(&mail, email)).await?);
    Ok(())
}

/// Tries the same code eight times at once, and returns how many tries were accepted.
async fn accepted_at_once(email: &str, code: &str) -> laravel::Result<usize> {
    let accepted = task::map(0..8, 8, async |_| EmailOtpCode::redeem(email, code).await).await?;
    Ok(accepted.into_iter().filter(|accepted| *accepted).count())
}

/// Returns how many tries were accepted when eight wrong ones and then eight right ones for one address, and eight
/// right ones for another, arrive at once, and how many tries the first address used.
async fn tries_at_once() -> laravel::Result<([usize; 3], Option<i32>)> {
    let _mail = mail::fake();
    let guessed = send_code("guessed@books.test").await?;
    let once = send_code("once@books.test").await?;

    // The wrong tries come first and open all the connections, so the right ones really arrive together.
    let accepted = [
        accepted_at_once("guessed@books.test", "no code").await?,
        accepted_at_once("guessed@books.test", &guessed).await?,
        accepted_at_once("once@books.test", &once).await?,
    ];
    let counted = db::query!("SELECT attempts FROM email_otp_codes WHERE email = 'guessed@books.test'")
        .scalar()
        .await?;
    Ok((accepted, counted))
}

#[laravel::test]
async fn codes_tried_at_the_same_time_stay_within_the_limits(_app: Application) -> laravel::Result<()> {
    let (external_app, database) = external_database::migrated_app("email_codes").await?;
    let outcome = external_app.scope(tries_at_once).await;
    external_database::drop_database(database).await?;

    assert_eq!(outcome?, ([0, 0, 1], Some(5)));
    Ok(())
}

/// Registers an address in a transaction that stays open.
async fn hold_address(url: &str) -> laravel::Result<PgConnection> {
    let mut colleague = PgConnection::connect(url).await?;
    colleague
        .batch(
            "BEGIN;
             INSERT INTO users (name, email, password, created_at, updated_at)
             VALUES ('First Person', 'taken@books.test', 'hash', now(), now())",
        )
        .await?;
    Ok(colleague)
}

/// Signs up with an address that a colleague takes while the request waits to save it.
async fn sign_up_at_the_same_moment(app: &Application, url: &str) -> laravel::Result<TestResponse> {
    let mut colleague = hold_address(url).await?;
    let form = json!({
        "name": "New Person",
        "email": "taken@books.test",
        "password": PASSWORD,
        "password_confirmation": PASSWORD,
    });
    let sign_up = async { app.post("/auth/register").json(form).await };
    let (answer, taken) = tokio::join!(sign_up, finish_once_waited_for(&mut colleague, 1, "SELECT 1"));
    taken?;
    Ok(answer)
}

#[laravel::test]
async fn an_address_taken_at_the_same_moment_is_an_error_on_the_field(_app: Application) -> laravel::Result<()> {
    let (external_app, database) = external_database::migrated_app("taken_address").await?;
    let url = external_database::database_url(&database)?;
    let app = external_app.clone();
    let answers = external_app
        .scope(async move || {
            let at_once = sign_up_at_the_same_moment(&app, &url).await?;
            let later = app
                .post("/auth/register")
                .json(json!({
                    "name": "New Person",
                    "email": "taken@books.test",
                    "password": PASSWORD,
                    "password_confirmation": PASSWORD,
                }))
                .await;
            Ok::<_, laravel::Error>([at_once, later])
        })
        .await;
    external_database::drop_database(database).await?;

    let [at_once, later] = answers?;
    at_once.assert_status(422).assert_invalid(&["email"]);
    assert_eq!(at_once.json(), later.json());
    Ok(())
}

/// Uses a code for an address that a colleague registers while the request waits to save it, and returns the accounts
/// with the address that have a confirmed email.
async fn code_at_the_same_moment(app: &Application, url: &str) -> laravel::Result<(TestResponse, Vec<String>)> {
    let _mail = mail::fake();
    let code = send_code("taken@books.test").await?;
    let mut colleague = hold_address(url).await?;
    let body = json!({ "email": "taken@books.test", "code": code });
    let sign_in = async { app.post("/auth/otp/verify").json(body).await };
    let (answer, taken) = tokio::join!(sign_in, finish_once_waited_for(&mut colleague, 1, "SELECT 1"));
    taken?;
    let names = db::query!("SELECT name FROM users WHERE email = 'taken@books.test' AND email_verified_at IS NOT NULL")
        .select_as()
        .await?;
    Ok((answer, names))
}

#[laravel::test]
async fn a_code_opens_the_account_that_was_registered_at_the_same_moment(_app: Application) -> laravel::Result<()> {
    let (external_app, database) = external_database::migrated_app("code_at_once").await?;
    let url = external_database::database_url(&database)?;
    let app = external_app.clone();
    let outcome = external_app
        .scope(async move || code_at_the_same_moment(&app, &url).await)
        .await;
    external_database::drop_database(database).await?;

    let (answer, names) = outcome?;
    answer.assert_ok();
    assert_eq!(answer.json()["user"]["name"], "First Person");
    assert_eq!(names, ["First Person"]);
    Ok(())
}

#[laravel::test]
async fn a_name_that_is_too_long_leaves_the_code_unused(app: Application) -> laravel::Result<()> {
    let _mail = mail::fake();
    let email = "long-name@books.test";
    let code = send_code(email).await?;
    let sign_up = |length: usize| {
        app.post("/auth/otp/verify")
            .json(json!({ "email": email, "code": code, "name": "n".repeat(length) }))
    };
    sign_up(121).await.assert_status(422).assert_invalid(&["name"]);
    sign_up(120).await.assert_ok();
    Ok(())
}

#[laravel::test]
async fn a_name_with_a_control_character_leaves_the_code_unused(app: Application) -> laravel::Result<()> {
    let _mail = mail::fake();
    let email = "control@books.test";
    let sign_up = json!({
        "name": "A\u{0}B",
        "email": email,
        "password": PASSWORD,
        "password_confirmation": PASSWORD,
    });
    app.post("/auth/register")
        .json(sign_up)
        .await
        .assert_status(422)
        .assert_invalid(&["name"]);

    let code = send_code(email).await?;
    let use_code = |name: &str| {
        app.post("/auth/otp/verify")
            .json(json!({ "email": email, "code": code, "name": name }))
    };
    use_code("A\u{0}B").await.assert_status(422).assert_invalid(&["name"]);
    use_code("Ana B").await.assert_ok();
    Ok(())
}

#[laravel::test]
async fn the_last_code_works_when_a_new_one_cannot_be_stored(_app: Application) -> laravel::Result<()> {
    let (_mail, email) = (mail::fake(), "stored@books.test");
    let code = send_code(email).await?;
    db::query!("ALTER TABLE email_otp_codes ADD CONSTRAINT no_new_codes CHECK (consumed_at IS NOT NULL) NOT VALID")
        .statement()
        .await?;

    assert!(send_code(email).await.is_err());
    assert!(EmailOtpCode::redeem(email, &code).await?);
    Ok(())
}
