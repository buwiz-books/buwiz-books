use app::mail::{EmailOtpMailable, EmailVerificationMailable, WorkspaceInvitationMailable};
use app::models::{EmailOtpCode, User};
use laravel::db;
use laravel::http::client;
use laravel::mail::{self, MailFake};
use laravel::task;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;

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

/// The code is sent in the background, and stored after its email.
async fn wait_for_code(email: &str) -> laravel::Result<()> {
    for _ in 0..200 {
        if EmailOtpCode::is_usable(email).await? {
            return Ok(());
        }
        task::sleep(20.milliseconds()).await;
    }
    panic!("no code for {email}");
}

fn last_code(mail: &MailFake) -> String {
    let sent = mail.sent::<EmailOtpMailable>();
    sent.last().expect("an email with a code").mailable().code.clone()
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
        assert_eq!(mail.sent::<EmailOtpMailable>().len(), 0);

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
        app.post(paths[1])
            .json(json!({ "email": "stranger@books.test", "code": code }))
            .await
            .assert_status(422)
            .assert_invalid(&["code"]);
    }
    app.assert_database_count("users", 0).await;
    Ok(())
}

#[laravel::test(app = invited_only)]
async fn asking_for_a_code_says_the_same_to_everybody(app: Application) -> laravel::Result<()> {
    let mail = mail::fake();
    let member = User::factory().state(|user, _| user.email(JEN)).create().await?;
    let mut answers = Vec::new();
    for email in ["stranger@books.test", &member.email] {
        let answer = app.post("/auth/otp/request").json(json!({ "email": email })).await;
        answer.assert_ok();
        answers.push(answer.json());
    }
    assert_eq!(answers[0], answers[1]);

    wait_for_code(&member.email).await?;
    mail.assert_sent_times::<EmailOtpMailable>(1);
    Ok(())
}

#[laravel::test(app = invited_only_with_resend)]
async fn asking_for_a_code_says_the_same_when_the_email_fails(app: Application) -> laravel::Result<()> {
    let _outage = client::fake().with("api.resend.com/*", 503);
    User::factory().state(|user, _| user.email(JEN)).create().await?;
    let mut answers = Vec::new();
    for email in ["stranger@books.test", JEN] {
        let answer = app.post("/auth/otp/request").json(json!({ "email": email })).await;
        answer.assert_ok();
        answers.push(answer.json());
    }
    assert_eq!(answers[0], answers[1]);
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
    let ask = json!({ "email": JEN });
    app.post("/auth/otp/request").json(ask).await.assert_ok();
    wait_for_code(JEN).await?;
    app.post("/auth/otp/verify")
        .json(json!({ "email": JEN, "code": last_code(&mail) }))
        .await
        .assert_ok();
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
